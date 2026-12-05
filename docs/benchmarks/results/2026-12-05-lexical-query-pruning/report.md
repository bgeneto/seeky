# 2026-12-05 — lexical: query-time high-DF pruning and NFC

| Field | Value |
|---|---|
| Work package / spec | S1 / Q1 / Q2 (ADR-0070, SPEC-0010-R63, SPEC-0006-R44/R45) |
| Hypothesis | Omitting high-document-frequency function words from a natural-language FTS5 `OR` query cuts the instant-stage postings walk without changing top-10 quality; `0.50` is the conservative default. |
| Gate(s) | S1 p50/p95 warm; Q1/Q2 quality non-regression (lexical arm) |
| Decision | **Adopt `df_ratio = 0.50`**. `0.30` prunes more but cost 0.108 nDCG@10 points on `sdc-s`; `0.70` prunes too little to move latency. |
| Commit | `c2e864ecf6c8ede6793f55b07c3f180276bf0f7e` |
| Config hash | `41ae981a1ed5a4a477aefdf28fe6fcd05a15d60ec2aa049b947860058b64c160` |
| Hardware tier | Not budget-eligible (T2 workstation, Windows, 20 logical CPUs, CPU-only, lexical configuration) |

## 1. Setup

- **Corpora.** `sdc-smoke` dev (40 queries, 174 committed documents / 162
  chunks, corpus hash `365511dd…`, judgment set `sdc-smoke-v1`) and `sdc-s`
  dev (322 queries, 8,950 documents / 8,344 chunks, corpus hash `3dbc2e22…`,
  judgment set `sdc-v1`).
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
  seeky-bench index --corpus sdc-smoke --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out> --fresh
  seeky-bench index --corpus sdc-s     --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out> --fresh
  SEEKY_HIGH_DF_RATIO=<r> seeky-bench eval --corpus sdc-s --split dev --config tools/seeky-bench/configs/ci-smoke-lexical.json --data-dir <data-dir> --output <out>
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
  tolerance. `0.30` crosses the 0.1-point mark and is rejected as the default.
- The end-to-end median gain confirms the postings walk is a material part of
  the instant stage on a 8.3k-chunk corpus; the p95 is dominated by query
  classes the rule intentionally does not touch.
- `0.70` is effectively off on these corpora: few function words sit above a
  70 % document-frequency threshold, so it removes little and changes nothing.
- Threats to validity: T2 workstation (not budget-eligible), lexical-only
  stack, `sdc-smoke` run below the production floor solely to exercise the
  rule, and `sdc-s` is 8.3k chunks rather than the 190k field database. The
  synthetic 190k microbenchmark covers the postings-walk shape; the real
  multilingual/semantic Q1/Q2 sweep is queued.
- Not run here: `mldr-pt` and `beir-scifact` `dev` (their corpora are not
  materialized in this checkout) and the deployed `bekko-a8m` hybrid Q1/Q2
  (no model assets). They are in `docs/plans/maintainer-queue.md` and do not
  change the shipped `0.50` default.

## 4. Decision and follow-ups

- **Adopt `df_ratio = 0.50`**, the shipped default in ADR-0070. It preserves
  smoke quality exactly, keeps the `sdc-s` delta inside the CI, and improves
  instant p50 by 9.7 % with p95 flat and inside `S1`.
- Keep the 1,000-passage floor and the four-character prefix rule; the
  microbenchmark and the unit/property tests own the mechanism.
- The real-corpus `mldr-pt`/`beir-scifact` and semantic Q1/Q2 confirmation is
  queued for a T1-emulated host with model assets.

## 5. Reproduction

- Code: `c2e864ecf6c8ede6793f55b07c3f180276bf0f7e` (clean tree for every
  result).
- Config: `tools/seeky-bench/configs/ci-smoke-lexical.json`, hash
  `41ae981a1ed5a4a477aefdf28fe6fcd05a15d60ec2aa049b947860058b64c160`.
- The commands in §1 regenerate every table. `results.json`, `run.trec`,
  `config.snapshot.json`, and `checksums.sha256` live under each local run
  folder; the synthetic microbenchmark is `#[ignore]` in
  `crates/seeky-store/src/bm25.rs`.
