# 2026-12-08 — Fusion: `Navigational` filename weight re-run on `E1d` (ADR-0086 Decision 2)

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-08-filename-digit-terms`](../../../plans/2026-12-08-filename-digit-terms/plan.md) `S2.2` / SPEC-0010-R42, [ADR-0086](../../../adr/0086-filename-digit-terms-and-navigational-rerun.md) Decision 2, which applies the [ADR-0085](../../../adr/0085-navigational-filename-fusion-weight.md) protocol verbatim |
| Hypothesis | With one-character numeric filename terms (ADR-0086 Decision 1, adopted), a larger `Navigational` filename weight no longer lets same-stem code siblings outrank the file a code identifier names. The ADR-0085 gain on file-name queries can then be adopted. |
| Gate(s) | ADR-0085 G1–G6 and its selection rule, re-registered by ADR-0086 before any arm ran (`S1.1`, commit `62a0e3d0`; classes and commands `S2.1`, commit `4912c812`) |
| Decision | **Adopt `w = 4`.** All five arms pass G1–G5, with Holm-adjusted p ≤ 0.0076. The selection rule picks the smallest eligible arm, `w = 4`. It passes G6: Hybrid cold S2 p95 26.60 ms against 26.66 ms for `e1d`, T1-emulated, not budget-eligible. The `Navigational` row becomes `filename 4 : lexical 1 : dense 1`. |
| Commit | Binary built from `plan/filename-digit-terms` at `3b8b6968` (S1.2). No later commit changes code before S2.3. |
| Config hash | `e1d`: `dfdfe96ebae5f1fef2e94fc7b48f87fc3ac399c8a6245fad8b913543f4d3ddeb` (shipped default, `configs/e1.json`). Arms: `f75969e3` (w2), `14614b23` (w4), `5707f7ca` (w8), `67123885` (w16), `fbe5fb72` (w32). |
| Hardware tier | Quality: T2 (development machine, CPU only). G6: T1-emulated (CPUs 0–7, 12 GiB cap) without a verified quiet window, so **not budget-eligible**. The physical-T1 confirmation is queued for the maintainer. |

## 1. Setup

- **Procedure.** Exactly [`commands.md`](commands.md).
  - One `seeky-bench` release binary built at `3b8b6968` (SHA-256 `c18d64e0…`), run on SDC trees stamped with their declared dates (SPEC-0003-R40).
  - Every run (`e1d`, `e1db`, the five arms) builds its own six fresh indexes.
  - `e1d` is the ADR-0086 Decision 1 run ([`2026-12-08-filename-digit-terms`](../2026-12-08-filename-digit-terms/report.md)).
- **Datasets (`dev` only, ADR-0047):**
  - `sdc-s` with `sdc-v3`: 168 default queries, 38 `code_enabled`;
  - `sdc-smoke` with `sdc-smoke-v1`: 40 default, 5 `code_enabled`;
  - `code-semantic-distill` with `code-semantic-distill-v1`: 28;
  - `sdc-context-dev` with `sdc-context-dev-v1`: 48.
- **Systems.** `e1d` is the shipped default on the Decision 1 scorer. `d-nav-w{2,4,8,16,32}` is `e1d` with `fusion.class_weights.navigational.filename = w` ([`configs/`](configs/), copied unchanged from ADR-0085).
- **Class membership.** [`classes/`](classes/) was re-derived from the `e1d` indexes in `S2.1` and is identical to ADR-0085's: 29 / 7 / 8 / 3 / 4 / 0 `Navigational` queries.
- **Populations.** As in ADR-0085: the gates read the TSV populations; `eval --code-enabled` also scores the other configuration, which is reported for information only.
- **Statistics.**
  - Subset, category, and slice CIs: paired percentile bootstrap, 10,000 resamples, seed `20261208`, from [`raw-results/per-query-metrics.json`](raw-results/per-query-metrics.json).
  - Overall p-values: `seeky-bench compare`, Holm across the five arms ([`raw-results/compare-sdc-v3-e1d-vs-arms.json`](raw-results/compare-sdc-v3-e1d-vs-arms.json)).

## 2. Results

### Determinism control (`e1d` vs `e1db`)

| Set and configuration | Queries scored | Differing (query, metric) pairs |
|---|---:|---:|
| `sdc-v3` dev, default | 168 | 0 |
| `sdc-v3` dev, `code_enabled` | 206 | 0 |
| `sdc-smoke-v1` dev, default | 40 | 0 |
| `sdc-smoke-v1` dev, `code_enabled` | 45 | 0 |
| `code-semantic-distill-v1` dev | 28 | 0 |
| `sdc-context-dev-v1` dev, default | 48 | 0 |

### Significance on `sdc-v3` dev, all 168 queries (`seeky-bench compare`, Holm across the five arms)

| Arm | Δ nDCG@10 [95% CI] | p | Holm p | Δ weighted primary | Holm p (weighted) |
|---|---|---:|---:|---|---:|
| `d-nav-w2` | +0.71 [+0.22, +1.32] | 0.0076 | 0.0076 | +0.81 | 0.0120 |
| `d-nav-w4` | +1.38 [+0.65, +2.27] | 0.0002 | 0.0010 | +1.51 | 0.0015 |
| `d-nav-w8` | +2.03 [+0.86, +3.55] | 0.0003 | 0.0012 | +2.43 | 0.0020 |
| `d-nav-w16` | +2.10 [+0.77, +3.74] | 0.0013 | 0.0039 | +2.60 | 0.0066 |
| `d-nav-w32` | +2.10 [+0.69, +3.80] | 0.0030 | 0.0060 | +2.61 | 0.0066 |

### Gates per arm

| Arm | G1 `Navigational` subset (29) Δ [95% CI] | G2 overall Δ [95% CI]; worst category / slice | G3 | G4 smoke Δ; `filename_partial` / `mixed_semantic_metadata` | G5 guard subsets Δ (v3 code / smoke code / csd) | G5 per-query losses | Verdict |
|---|---|---|---|---|---|---|---|
| `d-nav-w2` | +4.13 [+1.47, +7.16] pass | +0.71 [+0.21, +1.32]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +0.99; +7.92 / +0.00 pass | +6.04 / +0.00 / +0.00 | none pass | passes G1–G5 |
| `d-nav-w4` | +8.00 [+4.39, +12.02] pass | +1.38 [+0.64, +2.25]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +1.10; +8.77 / +0.00 pass | +6.22 / +0.00 / +0.00 | none pass | passes G1–G5 |
| `d-nav-w8` | +11.77 [+5.85, +19.31] pass | +2.03 [+0.86, +3.48]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +1.30; +10.37 / +0.00 pass | +6.93 / +0.00 / +0.00 | none pass | passes G1–G5 |
| `d-nav-w16` | +12.14 [+5.26, +20.34] pass | +2.10 [+0.80, +3.69]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +1.30; +10.37 / +0.00 pass | +6.89 / +0.00 / +0.00 | none pass | passes G1–G5 |
| `d-nav-w32` | +12.15 [+4.69, +20.67] pass | +2.10 [+0.72, +3.79]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +1.30; +10.37 / +0.00 pass | +6.84 / +0.00 / +0.00 | none pass | passes G1–G5 |

### Overall and `Navigational`-subset nDCG@10 per set (Δ against `e1d`, paired bootstrap 95% CI)

| Set and configuration | n / `Navigational` | `e1d` all | `w2` Δ all | `w4` Δ all | `w8` Δ all | `w16` Δ all | `w32` Δ all | `e1d` subset | `w2` Δ subset | `w4` Δ subset | `w8` Δ subset | `w16` Δ subset | `w32` Δ subset |
|---|---|---:|---|---|---|---|---|---:|---|---|---|---|---|
| `sdc-v3` dev, default | 168 / 29 | 80.10 | +0.71 [+0.21, +1.32] | +1.38 [+0.64, +2.25] | +2.03 [+0.86, +3.48] | +2.10 [+0.80, +3.69] | +2.10 [+0.72, +3.79] | 66.13 | +4.13 [+1.47, +7.16] | +8.00 [+4.39, +12.02] | +11.77 [+5.85, +19.31] | +12.14 [+5.26, +20.34] | +12.15 [+4.69, +20.67] |
| `sdc-v3` dev, `code_enabled` | 38 / 7 | 98.32 | +1.11 [+0.00, +3.01] | +1.15 [+0.00, +3.11] | +1.28 [+0.00, +3.47] | +1.27 [+0.00, +3.45] | +1.26 [+0.00, +3.42] | 90.87 | +6.04 [+0.00, +14.58] | +6.22 [+0.00, +15.13] | +6.93 [+0.00, +16.89] | +6.89 [+0.00, +16.76] | +6.84 [+0.00, +16.61] |
| `sdc-smoke-v1` dev, default | 40 / 8 | 70.96 | +0.99 [+0.00, +2.90] | +1.10 [+0.00, +3.11] | +1.30 [+0.00, +3.52] | +1.30 [+0.00, +3.52] | +1.30 [+0.00, +3.52] | 93.52 | +4.95 [+0.00, +14.18] | +5.48 [+0.00, +14.71] | +6.48 [+0.00, +15.71] | +6.48 [+0.00, +15.71] | +6.48 [+0.00, +15.71] |
| `sdc-smoke-v1` dev, `code_enabled` | 5 / 3 | 100.00 | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | 100.00 | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] |
| `code-semantic-distill-v1` dev | 28 / 4 | 95.11 | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | 100.00 | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] |
| `sdc-context-dev-v1` dev, default | 48 / 0 | 82.84 | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | — | — | — | — | — | — |

### `sdc-v3` dev default: per category and language slice (Δ nDCG@10 against `e1d`)

| Slice (n) | `e1d` | `w2` | `w4` | `w8` | `w16` | `w32` |
|---|---:|---:|---:|---:|---:|---:|
| category `conceptual` (5) | 45.29 | +0.00 | +0.00 | +0.00 | +0.00 | +0.00 |
| category `cross_language` (13) | 27.43 | +0.00 | +0.00 | +0.00 | +0.00 | +0.00 |
| category `exact_identifier` (35) | 100.00 | +0.00 | +0.00 | +0.00 | +0.00 | +0.00 |
| category `exploratory` (3) | 47.31 | +0.00 | +0.00 | +0.00 | +0.00 | +0.00 |
| category `filename_partial` (11) | 24.47 | +3.35 | +10.16 | +19.71 | +20.33 | +20.34 |
| category `known_item` (39) | 95.41 | +0.00 | +0.00 | +0.00 | +0.00 | +0.00 |
| category `mixed_semantic_metadata` (18) | 91.59 | +4.61 | +6.68 | +6.92 | +7.14 | +7.14 |
| category `needle_in_haystack` (44) | 81.64 | +0.00 | +0.00 | +0.00 | +0.00 | +0.00 |
| language `cross_lingual` (13) | 27.43 | +0.00 | +0.00 | +0.00 | +0.00 | +0.00 |
| language `en` (81) | 84.59 | +0.36 | +1.04 | +0.93 | +0.59 | +0.43 |
| language `non_latin_non_regression` (7) | 100.00 | +0.00 | +0.00 | +0.00 | +0.00 | +0.00 |
| language `other` (24) | 92.58 | +1.15 | +1.27 | +1.37 | +1.84 | +2.69 |
| language `pt` (43) | 77.35 | +1.46 | +2.72 | +5.43 | +6.04 | +5.88 |

### Every `Navigational` query: nDCG@10 (Success@1)

| Set | Query | Category | `e1d` | `w2` | `w4` | `w8` | `w16` | `w32` |
|---|---|---|---:|---:|---:|---:|---:|---:|
| sdc-v3 | `q-sdc-v1-000406` | filename_partial | 0.684 (1) | 0.684 (1) | 0.684 (1) | 0.806 (1) | 0.666 (1) | 0.583 (1) |
| sdc-v3 | `q-sdc-v1-000408` | filename_partial | 0.362 (1) | 0.413 (1) | 0.498 (1) | 0.399 (1) | 0.399 (1) | 0.399 (1) |
| sdc-v3 | `q-sdc-v1-000411` | filename_partial | 0.441 (0) | 0.440 (0) | 0.565 (1) | 0.464 (1) | 0.384 (1) | 0.384 (1) |
| sdc-v3 | `q-sdc-v1-000427` | filename_partial | 0.518 (1) | 0.555 (1) | 0.708 (1) | 0.632 (1) | 0.583 (1) | 0.532 (1) |
| sdc-v3 | `q-sdc-v1-000440` | filename_partial | 0.000 (0) | 0.185 (0) | 0.215 (0) | 0.240 (0) | 0.351 (0) | 0.556 (1) |
| sdc-v3 | `q-sdc-v1-000453` | filename_partial | 0.083 (0) | 0.000 (0) | 0.111 (0) | 0.166 (0) | 0.242 (0) | 0.242 (0) |
| sdc-v3 | `q-sdc-v1-000457` | filename_partial | 0.000 (0) | 0.000 (0) | 0.000 (0) | 0.237 (0) | 0.387 (0) | 0.387 (0) |
| sdc-v3 | `q-sdc-v1-000458` | filename_partial | 0.000 (0) | 0.177 (0) | 0.185 (0) | 0.307 (0) | 0.307 (0) | 0.307 (0) |
| sdc-v3 | `q-sdc-v1-000461` | filename_partial | 0.000 (0) | 0.000 (0) | 0.000 (0) | 0.237 (0) | 0.307 (0) | 0.307 (0) |
| sdc-v3 | `q-sdc-v1-000467` | filename_partial | 0.603 (0) | 0.606 (0) | 0.570 (0) | 0.487 (1) | 0.396 (1) | 0.361 (1) |
| sdc-v3 | `q-sdc-v1-000475` | filename_partial | 0.000 (0) | 0.000 (0) | 0.272 (0) | 0.885 (1) | 0.906 (1) | 0.871 (1) |
| sdc-v3 | `q-sdc-v1-000569` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000570` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000574` | mixed_semantic_metadata | 0.956 (1) | 0.956 (1) | 0.983 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000584` | mixed_semantic_metadata | 0.946 (1) | 0.946 (1) | 0.946 (1) | 0.946 (1) | 0.946 (1) | 0.946 (1) |
| sdc-v3 | `q-sdc-v1-000586` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000595` | mixed_semantic_metadata | 0.833 (1) | 1.000 (1) | 1.000 (1) | 0.986 (1) | 0.986 (1) | 0.986 (1) |
| sdc-v3 | `q-sdc-v1-000597` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000598` | mixed_semantic_metadata | 0.743 (1) | 0.784 (1) | 0.942 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000609` | mixed_semantic_metadata | 0.920 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000611` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000612` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000614` | mixed_semantic_metadata | 0.990 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000622` | mixed_semantic_metadata | 0.605 (0) | 0.877 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000624` | mixed_semantic_metadata | 0.938 (1) | 0.938 (1) | 0.938 (1) | 0.938 (1) | 0.938 (1) | 0.938 (1) |
| sdc-v3 | `q-sdc-v1-000629` | mixed_semantic_metadata | 0.798 (1) | 0.854 (1) | 0.898 (1) | 0.907 (1) | 0.947 (1) | 0.947 (1) |
| sdc-v3 | `q-sdc-v1-000646` | mixed_semantic_metadata | 0.962 (1) | 0.962 (1) | 0.983 (1) | 0.956 (1) | 0.956 (1) | 0.956 (1) |
| sdc-v3 | `q-sdc-v1-000647` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3 | `q-sdc-v1-000649` | mixed_semantic_metadata | 0.797 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3-code | `q-sdc-v1-000001` | code_search | 0.535 (1) | 0.833 (1) | 0.846 (1) | 0.883 (1) | 0.880 (1) | 0.877 (1) |
| sdc-v3-code | `q-sdc-v1-000013` | code_search | 0.827 (1) | 0.950 (1) | 0.950 (1) | 0.963 (1) | 0.963 (1) | 0.963 (1) |
| sdc-v3-code | `q-sdc-v1-000021` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3-code | `q-sdc-v1-000023` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3-code | `q-sdc-v1-000049` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3-code | `q-sdc-v1-000058` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-v3-code | `q-sdc-v1-000069` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke | `q-sdc-smoke-v1-000026` | filename_partial | 0.850 (1) | 0.877 (1) | 0.920 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke | `q-sdc-smoke-v1-000028` | filename_partial | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke | `q-sdc-smoke-v1-000030` | filename_partial | 0.631 (0) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke | `q-sdc-smoke-v1-000036` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke | `q-sdc-smoke-v1-000037` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke | `q-sdc-smoke-v1-000038` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke | `q-sdc-smoke-v1-000039` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke | `q-sdc-smoke-v1-000040` | mixed_semantic_metadata | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke-code | `q-sdc-smoke-v1-000001` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke-code | `q-sdc-smoke-v1-000002` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| sdc-smoke-code | `q-sdc-smoke-v1-000005` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| csd | `q-code-distill-0027` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| csd | `q-code-distill-0028` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| csd | `q-code-distill-0029` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| csd | `q-code-distill-0030` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |

### Queries of the other configuration scored in the same run (informational)

| Set and configuration | Extra queries | Changed in any metric (`w2` / `w4` / `w8` / `w16` / `w32`) |
|---|---:|---|
| `sdc-v3` dev, `code_enabled` | 168 | 0 / 0 / 0 / 0 / 0 |
| `sdc-smoke-v1` dev, `code_enabled` | 40 | 0 / 0 / 0 / 0 / 0 |

### Selection rule

- `b` is the arm with the highest `sdc-v3` `Navigational`-subset nDCG@10: `w = 32` at 78.28 (`w = 16` 78.28, `w = 8` 77.90, `w = 4` 74.13, `w = 2` 70.27).
- An arm is eligible if it is within 1.0 point of `b`, or if the paired 95 % CI of `b − arm` on the subset includes 0.

| Arm | `b − arm` on the subset [95% CI] | Eligible |
|---|---|---|
| `w = 2` | +8.01 [+1.45, +15.99] | no |
| `w = 4` | +4.15 [−1.54, +10.60] | **yes** (the CI includes 0) |
| `w = 8` | +0.38 [−2.59, +3.70] | yes |
| `w = 16` | +0.00 [−1.28, +1.78] | yes |
| `w = 32` | — | yes |

The smallest eligible arm is **`w = 4`**.

### G6 — latency of the selected arm

T1-emulated, Hybrid, cold query cache, 30 repetitions, run back to back:

| System | S2 (Hybrid) p95 | lexical p95 | filename p95 | fuse p95 |
|---|---:|---:|---:|---:|
| `e1d` | 26.66 ms | 7.81 ms | 1.21 ms | 0.073 ms |
| `d-nav-w4` | **26.60 ms** | 7.83 ms | 1.21 ms | 0.071 ms |

- **Verdict:** pass. The ratio is 0.998, within the 1.10 limit.
- **Status:** exploratory, not budget-eligible. Both runs report that the quiet window was not verified ([`raw-results/perf/`](raw-results/perf/)).
- **Re-measurement:** not needed. The weight adds no work.

### Opt-in rerank path (`rr512`, informational, `sdc-v3` dev default)

| System | All 168 | `Navigational` subset (29) |
|---|---:|---:|
| `rr512-e1d` | 80.32 | 64.62 |
| `rr512-d-nav-w4` | 80.62 | 66.38 |
| Δ [95% CI] | +0.30 [−0.08, +0.79] | +1.76 [−0.43, +4.38] |

A tie with a positive point estimate, and no non-`Navigational` query changes. There is no loss to state in ADR-0086's consequences.

## 3. Analysis

- **The ADR-0085 G5 failure is gone.** `q-sdc-smoke-v1-000002` and `-000005` keep nDCG@10 1.000 and Success@1 at every weight. With the digit term, the filename channel ranks the named file first ([`2026-12-08-filename-digit-terms`](../2026-12-08-filename-digit-terms/report.md) §2). A larger filename weight therefore agrees with the content channels instead of overriding them.
- **Everything else reproduces ADR-0085.** ADR-0086 Decision 1 changed no query in `sdc-v3` default or `sdc-smoke-v1` default, and the arm numbers there equal the ADR-0085 arms. The G1–G4 evidence is the same:
  - `filename_partial` +10.16 and `mixed_semantic_metadata` +6.68 at `w = 4`;
  - no category or language slice drops;
  - no non-`Navigational` query changes in any of the nine metrics, on any set.
- **Why `w = 4` and not 8–32.** The pre-registered rule takes the smallest arm whose subset score is statistically tied with the best (`b − w4` CI includes 0), that is, the arm closest to the old default. Larger weights recover more `filename_partial` (+19.71 at `w = 8`). They also lower some named-file scores: `q-sdc-v1-000406` and `-000467` drop at `w ≥ 16`.
- **Guard sets.** At `w = 4`, the `sdc-v3` `code_enabled` `Navigational` subset gains +6.22 with no per-query loss. Smoke `code_enabled` and `code-semantic-distill` stay at 100.00.

## 4. Threats to validity

- `dev` only, with no held-out confirmation (ADR-0047). The `Navigational` populations are small (29, 8, 7, 3, 4) and template-generated, so the numbers are exploratory.
- G6 ran T1-emulated without a verified quiet window. The physical-T1 check is queued for the maintainer.
- `compare` used its default seed; the subset CIs use seed `20261208`.

## 5. Reproduction

Follow [`commands.md`](commands.md) with the `e1d`, `e1db`, and `d-nav-w<w>` labels.

The G6 pair has to start with the process already pinned to CPUs 0–7: `seeky-bench perf` refuses `--cpus 0-7` otherwise, with `TIER_CONFLICT`. On Windows:

```bat
start "" /B /WAIT /AFFINITY FF seeky-bench.exe perf ...
```
