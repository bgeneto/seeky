# Identifier Class RRF Weight Sweep (`S2.2`)

> **Erratum (2026-12-08, text only; no number below is changed).** The SDC trees this report evaluated on the development machine carried one pinned file mtime, `2020-01-01T00:00:00Z`, instead of each file's declared `modified_at`. Date-windowed queries (`mixed_semantic_metadata`) were therefore unanswerable for every arm, except the few whose window contains that instant, and filename-score ties ordered by `modified` were decided by a constant. Comparisons between arms measured on the same tree remain like-for-like, but absolute values and the `mixed_semantic_metadata` slice do not describe the engine. Corrected baseline: [`2026-12-08-declared-mtime-baseline`](../2026-12-08-declared-mtime-baseline/report.md) (`sdc-v3` dev, shipped default: `70.48` pinned → `80.09` declared).

- **Date:** 2026-12-07
- **Plan:** [`2026-12-07-search-relevance-funnel-bottlenecks`](../../plans/2026-12-07-search-relevance-funnel-bottlenecks/plan.md) (Wave 3, `S2.2`)
- **ADR:** [`ADR-0083`](../../adr/0083-relevance-funnel-filename-scoring-and-identifier-clause.md) (Decision 4, Decision 5; conditionally supersedes the ADR-0054 Identifier row)
- **Code revision:** `0147d0d2` (on top of Wave 2 winner `FilenameScoring::Scored` + `S2.4` winner `IdentifierContext::Scored`)
- **Reference baseline:** `S2.4` `prog-scored-id-scored` / `rr512-scored-id-scored` (`Identifier: lexical 1.0, dense 1.0, filename 0.1`, [`2026-12-07-identifier-clause`](../2026-12-07-identifier-clause/report.md))
- **Disclosure (ADR-0047):** **Decided on `dev` only; no held-out `test` confirmation (ADR-0047).** Grid tuning ran solely on `sdc-v3` dev; confirmation sets (`sdc-smoke-v1`, `sdc-context-dev`) were evaluated once on the selected candidate.

## 1. Summary and decision (D15)

Sweeping the pre-registered 3×3 grid (`lexical ∈ {2, 3, 4} × filename ∈ {0.1, 0.25, 0.5}`, `dense = 1.0`, every point satisfying `w_l / (60 + r) > (1 + w_f) / 61` for `r ≤ 3`) on `sdc-v3` dev (`prog` primary) produces a statistically significant gain across every grid point with zero regressions (Q2 PASS):

- **`lexical = 2.0, dense = 1.0, filename = 0.1` (adopted, D15):**
  - `sdc-v3` dev (`prog` primary): macro nDCG@10 `68.72 → 70.48` (**`+1.76 [+0.66, +3.08]`**), weighted `63.39 → 64.95` (**`+1.56 [+0.57, +2.73]`**), MRR@10 `74.85 → 77.23`, Success@1 `70.24 → 75.00` (`8/168` changed, all improved).
  - `exact_identifier` (n = 35): **`92.62 → 100.00`** (`+7.38 [+3.16, +12.65]`, **35/35 Hit@1**).
  - `needle_in_haystack` (n = 44): `80.81 → 81.64` (`+0.84`).
  - `known_item` (n = 39): `94.68 → 94.68` (`+0.00`).
  - **Q2 check:** PASS (`worst slice delta +0.00`).
  - **Held-out confirmation (`prog`):** `sdc-smoke-v1` `60.96 → 60.96` (`+0.00`), `sdc-context-dev` `82.84 → 82.84` (`+0.00`).
  - **Opt-in `rr512`:** `sdc-v3` `69.41 → 71.16` (`+1.76 [+0.66, +3.08]`, weighted `64.43 → 65.99`), `sdc-smoke-v1` `61.07 → 61.07` (`+0.00`), `sdc-context-dev` `87.83 → 87.83` (`+0.00`).
- **Tie-break:** `lexical = 3` and `lexical = 4` are identical (`+0.00`) to `lexical = 2` at every filename weight. Raising `filename` from `0.10` to `0.25` (`+0.09 [−0.13, +0.40]`, weighted `+0.14 [−0.13, +0.57]`) or `0.50` (`+0.08 [−0.15, +0.42]`) is a statistical tie whose CI crosses 0. Per ADR-0083 Decisions 4–5 (ties go to the smallest lexical weight and closest to the current default), **`Identifier: lexical = 2.0, dense = 1.0, filename = 0.1`** is adopted (default flips at `S5.2`, superseding the ADR-0054 Identifier row).

## 2. Full 3×3 grid on `sdc-v3` dev (`prog` primary, vs `S2.4` `l=1.0, f=0.10`)

| `lexical` | `filename` | Macro nDCG@10 | Delta (95% CI) | Weighted nDCG@10 | Weighted Delta (95% CI) | MRR@10 | Success@1 | Worst Q2 slice |
|---:|---:|---:|---|---:|---|---:|---:|---:|
| 1.0 (`S2.4`) | 0.10 | 68.72 | — | 63.39 | — | 74.85 | 70.24 | — |
| **2.0 (adopted)** | **0.10** | **70.48** | **`+1.76 [+0.66, +3.08]`** | **64.95** | **`+1.56 [+0.57, +2.73]`** | **77.23** | **75.00** | **`+0.00`** |
| 2.0 | 0.25 | 70.57 | `+1.85 [+0.73, +3.16]` | 65.09 | `+1.70 [+0.65, +2.92]` | 77.23 | 75.00 | `+0.00` |
| 2.0 | 0.50 | 70.56 | `+1.84 [+0.72, +3.15]` | 65.08 | `+1.69 [+0.64, +2.92]` | 77.23 | 75.00 | `+0.00` |
| 3.0 | 0.10 | 70.48 | `+1.76 [+0.66, +3.08]` | 64.95 | `+1.56 [+0.57, +2.73]` | 77.23 | 75.00 | `+0.00` |
| 3.0 | 0.25 | 70.57 | `+1.85 [+0.73, +3.16]` | 65.09 | `+1.70 [+0.65, +2.92]` | 77.23 | 75.00 | `+0.00` |
| 3.0 | 0.50 | 70.56 | `+1.84 [+0.72, +3.15]` | 65.08 | `+1.69 [+0.64, +2.92]` | 77.23 | 75.00 | `+0.00` |
| 4.0 | 0.10 | 70.48 | `+1.76 [+0.66, +3.08]` | 64.95 | `+1.56 [+0.57, +2.73]` | 77.23 | 75.00 | `+0.00` |
| 4.0 | 0.25 | 70.57 | `+1.85 [+0.73, +3.16]` | 65.09 | `+1.70 [+0.65, +2.92]` | 77.23 | 75.00 | `+0.00` |
| 4.0 | 0.50 | 70.56 | `+1.84 [+0.72, +3.15]` | 65.08 | `+1.69 [+0.64, +2.92]` | 77.23 | 75.00 | `+0.00` |

## 3. Confirmation sets and `rr512` arm (`l=2.0, d=1.0, f=0.10`)

| Set | Arm | Macro nDCG@10 vs `S2.4` | Paired 95% CI | Weighted nDCG@10 | MRR@10 | Success@1 |
|---|---|---:|---|---:|---:|---:|
| `sdc-v3` dev (168) | `prog` | `68.72 → 70.48` | `+1.76 [+0.66, +3.08]` | `63.39 → 64.95` | `74.85 → 77.23` | `70.24 → 75.00` |
| | `rr512` | `69.41 → 71.16` | `+1.76 [+0.66, +3.08]` | `64.43 → 65.99` | `76.90 → 79.28` | `73.21 → 77.98` |
| `sdc-smoke-v1` dev (40) | `prog` | `60.96 → 60.96` | `+0.00 [+0.00, +0.00]` | — | `72.50 → 72.50` | `67.50 → 67.50` |
| | `rr512` | `61.07 → 61.07` | `+0.00 [+0.00, +0.00]` | — | `71.18 → 71.18` | `67.50 → 67.50` |
| `sdc-context-dev` (48) | `prog` | `82.84 → 82.84` | `+0.00 [+0.00, +0.00]` | — | `78.78 → 78.78` | `66.67 → 66.67` |
| | `rr512` | `87.83 → 87.83` | `+0.00 [+0.00, +0.00]` | — | `85.19 → 85.19` | `79.17 → 79.17` |

## 4. Reproduction

- Configs: [`configs/`](configs/). Raw JSON outputs: [`raw-results/`](raw-results/).
- End-to-end invariant test: `identifier_lexical_match_outranks_dense_plus_filename_noise` in `crates/seeky-search/tests/identifier_fusion.rs`.
- Wave 3 complete; next step: Wave 4 `S3.3` (Conceptual lexical weight sweep).
