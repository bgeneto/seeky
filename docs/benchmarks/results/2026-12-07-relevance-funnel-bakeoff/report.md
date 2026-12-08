# Relevance Funnel Final Combined Bake-Off (`S5.1`)

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

- **Date:** 2026-12-07
- **Plan:** [`2026-12-07-search-relevance-funnel-bottlenecks`](../../plans/2026-12-07-search-relevance-funnel-bottlenecks/plan.md) (Wave 5, `S5.1`)
- **ADR:** [`ADR-0083`](../../adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md)
- **Code revision:** `e3fce582` (post Waves 2–4, zero tuning during confirmation)
- **Baseline reference:** `S1.4` post-D10 baseline ([`2026-12-07-relevance-funnel-baseline` §6](../2026-12-07-relevance-funnel-baseline/report.md#6-2026-12-07--post-d10--s14-re-baseline-reference-for-b0-and-prog)); pre-D10 `S1.3` baseline comparisons are reported alongside.
- **Disclosure (ADR-0047):** **Decided on `dev` only; no held-out `test` confirmation (ADR-0047).** Confirmation sets (`sdc-smoke-v1`, `sdc-context-dev`) were never tuned on; T1-emulated latency runs are labeled exploratory (physical-T1 confirmation queued in `maintainer-queue.md`, plan Open question 1).

## 1. Pre-declared final configuration (Waves 2–4 summary)

| Lever | Decision | Adopted default | Source ADR impact |
|---|---|---|---|
| Filename scoring mode (`S4.1`–`S4.4`) | **Adopted (D12)** | `FilenameScoring::Scored` (with D11 snapshot-pinned folded table) | Supersedes ADR-0031 decision 2 for progressive default |
| Absolute `title` signal (`S4.5`) | Not adopted (D13) | `false` (min-max unchanged) | SPEC-0010-R25 untouched |
| Identifier lexical clause (`S2.1`, `S2.3`, `S2.4`) | **Adopted (D14)** | `IdentifierContext::Scored` + short-identifier FTS5 phrase (`"e 3123"`) | SPEC-0010-R70 |
| Identifier RRF weights (`S2.2`) | **Adopted (D15)** | `lexical = 2.0, dense = 1.0, filename = 0.1` | Supersedes ADR-0054 Identifier row |
| Conceptual lexical weight (`S3.3`) | Not adopted (D16) | `dense = 3.0, lexical = 1.0, filename = 0.1` unchanged | ADR-0054 Conceptual row untouched |
| Opt-in rerank depth (`S3.2`) | Not adopted (D17) | `(documents = 10, max_pairs = 10)` unchanged | ADR-0081 decision 2 untouched |
| Non-reranked `document.score` order (`S3.4`) | Not adopted (D18) | `false` (`best.score` order unchanged) | ADR-0081 decision 2 & SPEC-0010-R24/R49 untouched |
| Frozen v1 path (`baseline_config`) | **Unchanged (D4)** | `Substring`, `Required`, ADR-0054 weights, `document.enabled = false` | SPEC-0010-R1 & goldens untouched |

## 2. Overall quality confirmation (paired 95% bootstrap CIs, 10,000 resamples, seed `20261207`)

### Against `S1.4` post-D10 reference baseline (primary gate)

| Set | Arm | Macro nDCG@10 | Paired 95% CI | Weighted nDCG@10 | Weighted 95% CI | MRR@10 | Success@1 | Gate |
|---|---|---:|---|---:|---|---:|---:|---|
| `sdc-v3` dev (168) | **`prog-final` (primary)** | `62.77 →` **`70.48`** | **`+7.71 [+4.62, +11.26]`** | `59.12 →` **`64.95`** | **`+5.83 [+3.19, +8.84]`** | `69.11 → 77.23` | `63.69 → 75.00` | **PASS** |
| | `rr512-final` (opt-in) | `63.12 → 71.16` | `+8.04 [+4.94, +11.55]` | `59.79 → 65.99` | `+6.20 [+3.58, +9.20]` | `69.66 → 79.28` | `64.88 → 77.98` | PASS |
| | `v1-final` (frozen B0) | `51.80 → 51.80` | `+0.00 [+0.00, +0.00]` | `47.49 → 47.49` | `+0.00 [+0.00, +0.00]` | `56.64 → 56.64` | `50.60 → 50.60` | **0/168 chg** |
| `sdc-smoke-v1` dev (40) | **`prog-final` (confirm)** | `58.71 →` **`60.96`** | `+2.25 [−0.24, +5.96]` | — | — | `68.96 → 72.50` | `62.50 → 67.50` | **PASS (≥ 0)** |
| | `rr512-final` (opt-in) | `60.02 → 61.07` | `+1.05 [−1.55, +3.78]` | — | — | `70.90 → 71.18` | `65.00 → 67.50` | info |
| | `v1-final` (frozen B0) | `56.17 → 56.17` | `+0.00 [+0.00, +0.00]` | — | — | `58.00 → 58.00` | `45.00 → 45.00` | **0/40 chg** |
| `sdc-context-dev` (48) | **`prog-final` (confirm)** | `82.71 →` **`82.84`** | `+0.13 [−2.49, +2.89]` | — | — | `78.54 → 78.78` | `64.58 → 66.67` | **PASS (≥ 0)** |
| | `rr512-final` (opt-in) | `88.87 → 87.83` | `−1.04 [−3.12, +0.00]` | — | — | `86.58 → 85.19` | `81.25 → 79.17` | info (1/48 chg) |
| | `v1-final` (frozen B0) | `59.02 → 59.02` | `+0.00 [+0.00, +0.00]` | — | — | `53.14 → 53.14` | `41.67 → 41.67` | **0/48 chg** |

### Against `S1.3` pre-D10 baseline (completeness)

| Set | Arm | Macro nDCG@10 vs `S1.3` | Paired 95% CI | Weighted nDCG@10 vs `S1.3` |
|---|---|---:|---|---:|
| `sdc-v3` dev (168) | `prog-final` | `62.77 → 70.48` | `+7.71 [+4.62, +11.26]` | `59.12 → 64.95` (`+5.83 [+3.19, +8.84]`) |
| | `rr512-final` | `63.12 → 71.16` | `+8.04 [+4.94, +11.55]` | `59.79 → 65.99` (`+6.20 [+3.58, +9.20]`) |
| `sdc-smoke-v1` dev (40) | `prog-final` | `59.62 → 60.96` | `+1.34 [−2.02, +5.35]` | — |
| | `rr512-final` | `59.92 → 61.07` | `+1.15 [+0.01, +2.67]` | — |
| `sdc-context-dev` (48) | `prog-final` | `82.71 → 82.84` | `+0.13 [−2.49, +2.89]` | — |
| | `rr512-final` | `88.87 → 87.83` | `−1.04 [−3.12, +0.00]` | — |

## 3. `sdc-v3` dev breakdown by category and language slice (Q2 check)

**Q2 PASS** in both arms (`prog-final` worst slice `−0.52` on `cross_language` / `cross_lingual`; `rr512-final` worst slice `−0.12`; threshold `−2.00`):

### By category

| Category | n | `S1.4` `prog` | `S5.1` `prog-final` | `prog` Delta (95% CI) | `S1.4` `rr512` | `S5.1` `rr512-final` | `rr512` Delta |
|---|---:|---:|---:|---|---:|---:|---:|
| `conceptual` | 5 | 45.29 | 45.29 | `+0.00 [+0.00, +0.00]` | 50.00 | 50.00 | `+0.00` |
| `cross_language` | 13 | 28.13 | 27.62 | `−0.52 [−1.54, +0.00]` | 31.98 | 31.86 | `−0.12` |
| `exact_identifier` | 35 | 80.82 | **100.00** | **`+19.18 [+9.56, +29.56]`** | 80.82 | **100.00** | `+19.18` |
| `exploratory` | 3 | 47.54 | 47.31 | `−0.23 [−0.70, +0.00]` | 52.49 | 52.68 | `+0.19` |
| `filename_partial` | 11 | 21.56 | 21.74 | `+0.18 [−3.03, +3.45]` | 21.14 | 24.83 | `+3.70` |
| `known_item` | 39 | 80.39 | **94.68** | **`+14.29 [+5.44, +24.33]`** | 80.39 | **94.68** | `+14.29` |
| `mixed_semantic_metadata` | 18 | 2.99 | 4.97 | `+1.98 [+0.00, +5.94]` | 2.50 | 5.05 | `+2.54` |
| `needle_in_haystack` | 44 | 80.81 | **81.64** | `+0.84 [+0.00, +2.52]` | 80.45 | 81.28 | `+0.84` |

### By language slice

| Language slice | n | `S1.4` `prog` | `S5.1` `prog-final` | `prog` Delta (95% CI) | `S1.4` `rr512` | `S5.1` `rr512-final` | `rr512` Delta |
|---|---:|---:|---:|---|---:|---:|---:|
| `pt` | 43 | 61.90 | **65.22** | **`+3.32 [+0.23, +7.25]`** | 62.19 | 66.11 | `+3.93` |
| `en` | 81 | 70.32 | **76.02** | **`+5.69 [+2.05, +10.21]`** | 70.29 | 76.27 | `+5.99` |
| `cross_lingual` | 13 | 28.13 | 27.62 | `−0.52 [−1.54, +0.00]` | 31.98 | 31.86 | `−0.12` |
| `other` | 24 | 57.49 | **75.84** | **`+18.35 [+5.62, +33.51]`** | 57.49 | 75.84 | `+18.35` |
| `non_latin_non_regression` | 7 | 63.11 | **100.00** | **`+36.89 [+10.54, +65.46]`** | 63.11 | **100.00** | `+36.89` |

## 4. Latency (T1-emulated, CPU-only, `-SkipPowerPlan`, exploratory / not budget-eligible)

| Stage / Benchmark | `S1.4` baseline p95 | `S5.1` final p50 | `S5.1` final p95 | `S5.1` final p99 | Budget | Notes |
|---|---:|---:|---:|---:|---|---|
| End-to-end `sdc-s` Instant (S1, cold, 504 q) | 10.99 ms | 2.05 ms | **8.54 ms** | 9.97 ms | ≤ 30 ms (**PASS**) | Filename p95 `1.05 ms`, lexical p95 `6.45 ms` |
| End-to-end `sdc-s` Hybrid (S2, cold, 504 q) | 144.10 ms | 17.99 ms | **28.42 ms** | 31.97 ms | ≤ 120 ms (**PASS**) | >4× under budget |
| Synthetic 100k filename channel (`S4.2`/`S4.4`, 504 q) | 90.43 ms (`Substring`) | 6.56 ms | **9.82 ms** | 10.91 ms | ≤ 30 ms (**PASS**) | D11 folded filename table cache (>3× headroom) |
| End-to-end `sdc-s` Reranked (S6, opt-in `(10,10)`, cold) | 839.37 ms | 478.40 ms | 592.62 ms | 601.78 ms | ≤ 500 ms (opt-in) | Unchanged `(10, 10)` default (D17); `21/189` eligible emitted |

## 5. Honest summary of gaps & follow-ups

- **Solved completely:** `exact_identifier` (`80.82 → 100.00`, `35/35` Hit@1), `non_latin_non_regression` (`63.11 → 100.00`), `known_item` (`80.39 → 94.68`), `pt` (`+3.32`), `en` (`+5.69`), and filename channel-only (`0.17 → 71.18` on `sdc-s`, `0.00 → 100.00` on `sdc-smoke`, `9.82 ms` p95 at 100k files).
- **Remaining open bottlenecks for follow-up plans (not changed here because pre-registered gates rejected their tuning levers):**
  - `cross_language` (`28.13 → 27.62` in `prog`): lowering Conceptual lexical weight (`S3.3`) gained `+9.23` on `sdc-v3` `cross_language` but regressed held-out `sdc-context-dev` (`−1.06`, D16), and deeper reranking (`S3.2`) was a statistical tie that breached cold S6 on T1-emulated CPU (D17).
  - End-to-end `filename_partial` (`21.56 → 21.74` in `prog`; `21.14 → 24.83` in `rr512`): `sql-scored` ranks the exact file #1 in the filename channel (`71.18`), but `Navigational` equal RRF (`1:1:1`) lets identical-body copies matching lexical+dense outrank it, and enabling `document.score` ordering globally (`S3.4`) regressed `sdc-context-dev` (`−4.88`, D18). A future class-scoped `Navigational` weight sweep can address this cleanly without touching Conceptual queries.
  - `Mixed` / `conceptual_min_terms` (`S3.1` dropped, D8): requires a judged short-query dev set.

## 6. Reproduction

- Configs: [`configs/`](configs/). Raw JSON outputs: [`raw-results/`](raw-results/).
- Next step: `S5.2` (adopt `FilenameScoring::Scored`, `IdentifierContext::Scored`, and `Identifier: lexical = 2.0, dense = 1.0, filename = 0.1` as defaults in `seeky-core`, update `DEFAULT_CONFIG_HASH`, flip SPEC-0006-R57 and SPEC-0010-R70 to `Implemented`, update ADR-0083, and run the full AGENTS.md §5 verification suite).
