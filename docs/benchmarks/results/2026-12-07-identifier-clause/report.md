# Identifier Clause Modes (`S2.4`) — `Required` vs `Dropped` vs `Scored`

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

- **Date:** 2026-12-07
- **Plan:** [`2026-12-07-search-relevance-funnel-bottlenecks`](../../plans/2026-12-07-search-relevance-funnel-bottlenecks/plan.md) (Wave 3, `S2.4`)
- **ADR:** [`ADR-0083`](../../adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md) (Decision 3, Decision 4, Decision 5)
- **Code revision:** `d0b330f9` (`S2.1` + `S2.3`, on top of Wave 2 winner `FilenameScoring::Scored`)
- **Reference baseline:** `S4.2` `prog-scored` / `rr512-scored` (`IdentifierContext::Required`, [`2026-12-07-scored-filename`](../2026-12-07-scored-filename/report.md)) and `S1.4` baseline ([`2026-12-07-relevance-funnel-baseline`](../2026-12-07-relevance-funnel-baseline/report.md) §6)
- **Disclosure (ADR-0047):** **Decided on `dev` only; no held-out `test` confirmation (ADR-0047).** Confirmation sets (`sdc-smoke-v1`, `sdc-context-dev`) were evaluated once without tuning.

## 1. Summary and decision

Both new identifier clause modes (`Dropped` and `Scored`, each with the `S2.3` short-identifier FTS5 phrase `"e 3123"`) pass the ADR-0083 correctness-fix adoption rule with large, statistically significant gains on `sdc-v3` dev, zero regressions across every category and language slice (Q2 PASS, worst slice delta `+0.00`), and exact non-regression (`+0.00`) on both held-out confirmation sets:

- **Primary endpoint (`prog`, rerank off) on `sdc-v3` dev (168 queries):**
  - Macro nDCG@10: `63.93 → 68.72` (**`+4.79 [+2.11, +7.89]`** vs `S4.2` `Required`; **`+5.95`** cumulative vs `S1.4` `62.77`).
  - Weighted nDCG@10: `60.23 → 63.39` (**`+3.17 [+1.14, +5.63]`** vs `S4.2`; **`+4.27`** cumulative vs `S1.4` `59.12`).
  - MRR@10: `69.57 → 74.85` (`+5.28`); Success@1: `64.29 → 70.24` (`+5.95`).
  - `exact_identifier` Hit@1: `25/35 → 28/35` (`22/35` at `S1.4`).
  - All 11 changed queries on `sdc-v3` improved; 0 queries regressed.
- **Named Q2 guardrails (`sdc-v3` dev, `prog`):**
  - `known_item` (n = 39): `81.73 → 94.68` (**`+12.95 [+4.11, +23.08]`**).
  - `needle_in_haystack` (n = 44): `80.81 → 80.81` (`+0.00 [+0.00, +0.00]`).
- **`Dropped` vs `Scored` tie-break (D14):** `Dropped` and `Scored` produce identical metrics across all three sets and both arms (`0` query differences on `sdc-v3`, `sdc-smoke-v1`, and `sdc-context-dev`), because identifiers in these corpora uniquely match one document. Under ADR-0083 Decision 4 ("ties between arms go to the arm closest to the current default") and Decision D3, **`IdentifierContext::Scored` is adopted**: unlike `Dropped`, it retains context terms in BM25 so multi-document identifier matches still rank the context-bearing document first, while ADR-0070 high-DF pruning strips stopword context terms before composition.

## 2. Overall end-to-end results (vs `S4.2` `Required`)

Paired 95% bootstrap CIs (10,000 resamples, seed `20261207`) against `S4.2` (`FilenameScoring::Scored`, `IdentifierContext::Required`):

| Set | Arm | Macro nDCG@10 | Paired 95% CI | Weighted nDCG@10 | MRR@10 | Success@1 | Changed |
|---|---|---:|---|---:|---:|---:|---:|
| `sdc-v3` dev (168) | `prog` `Required` (`S4.2`) | 63.93 | — | 60.23 | 69.57 | 64.29 | — |
| | `prog` `Dropped` | **68.72** | `+4.79 [+2.11, +7.89]` | **63.39** (`+3.17 [+1.14, +5.63]`) | 74.85 | 70.24 | 11/168 |
| | **`prog` `Scored` (adopted)** | **68.72** | **`+4.79 [+2.11, +7.89]`** | **63.39** (`+3.17 [+1.14, +5.63]`) | **74.85** | **70.24** | 11/168 |
| | `rr512` `Required` (`S4.2`) | 64.61 | — | 61.27 | 71.63 | 67.26 | — |
| | `rr512` `Dropped` | 69.41 | `+4.79 [+2.11, +7.89]` | 64.43 (`+3.17 [+1.14, +5.63]`) | 76.90 | 73.21 | 11/168 |
| | `rr512` `Scored` | 69.41 | `+4.79 [+2.11, +7.89]` | 64.43 (`+3.17 [+1.14, +5.63]`) | 76.90 | 73.21 | 11/168 |
| `sdc-smoke-v1` dev (40) | `prog` `Required` → `Dropped` / `Scored` | 60.96 → 60.96 | `+0.00 [+0.00, +0.00]` | — | 72.50 | 67.50 | 0/40 |
| | `rr512` `Required` → `Dropped` / `Scored` | 61.07 → 61.07 | `+0.00 [+0.00, +0.00]` | — | 71.18 | 67.50 | 0/40 |
| `sdc-context-dev` (48) | `prog` `Required` → `Dropped` / `Scored` | 82.84 → 82.84 | `+0.00 [+0.00, +0.00]` | — | 78.78 | 66.67 | 0/48 |
| | `rr512` `Required` → `Dropped` / `Scored` | 87.83 → 87.83 | `+0.00 [+0.00, +0.00]` | — | 85.19 | 79.17 | 0/48 |

## 3. `sdc-v3` dev breakdown by category and language slice (Q2 check)

Every slice delta is ≥ `0.00` (**Q2 PASS**, threshold `−2.00`):

### By category (`prog` primary)

| Category | n | `S4.2` `Required` | `S2.4` `Scored` (= `Dropped`) | Delta (95% CI) |
|---|---:|---:|---:|---|
| `conceptual` | 5 | 45.29 | 45.29 | `+0.00 [+0.00, +0.00]` |
| `cross_language` | 13 | 27.62 | 27.62 | `+0.00 [+0.00, +0.00]` |
| `exact_identifier` | 35 | 84.05 | **92.62** | **`+8.57 [+1.05, +17.89]`** |
| `exploratory` | 3 | 47.31 | 47.31 | `+0.00 [+0.00, +0.00]` |
| `filename_partial` | 11 | 21.74 | 21.74 | `+0.00 [+0.00, +0.00]` |
| `known_item` (guardrail) | 39 | 81.73 | **94.68** | **`+12.95 [+4.11, +23.08]`** |
| `mixed_semantic_metadata` | 18 | 4.97 | 4.97 | `+0.00 [+0.00, +0.00]` |
| `needle_in_haystack` (guardrail) | 44 | 80.81 | 80.81 | `+0.00 [+0.00, +0.00]` |

### By language slice (`prog` primary)

| Language slice | n | `S4.2` `Required` | `S2.4` `Scored` (= `Dropped`) | Delta (95% CI) |
|---|---:|---:|---:|---|
| `pt` | 43 | 59.10 | 59.10 | `+0.00 [+0.00, +0.00]` |
| `en` | 81 | 71.27 | **73.74** | `+2.47 [+0.00, +6.17]` |
| `cross_lingual` | 13 | 27.62 | 27.62 | `+0.00 [+0.00, +0.00]` |
| `other` | 24 | 57.42 | **72.76** | **`+15.34 [+4.17, +29.14]`** |
| `non_latin_non_regression` | 7 | 66.16 | **100.00** | **`+33.84 [+10.54, +62.42]`** |

## 4. Reproduction

- Configs: [`configs/`](configs/). Raw `seeky-bench eval` JSON outputs: [`raw-results/`](raw-results/).
- Next step: `S2.2` (Identifier class RRF weight sweep on top of `FilenameScoring::Scored` + `IdentifierContext::Scored`).
