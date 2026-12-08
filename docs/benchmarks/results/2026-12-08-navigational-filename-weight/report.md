# 2026-12-08 — Fusion: `Navigational` filename weight sweep (`S2.2`)

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-08-declared-mtimes-and-navigational-fusion`](../../../plans/2026-12-08-declared-mtimes-and-navigational-fusion/plan.md) `S2.2` / SPEC-0010-R42, [ADR-0085](../../../adr/0085-navigational-filename-fusion-weight.md) |
| Hypothesis | Raising the `Navigational` filename weight of the class-weighted RRF (`1 : 1 : 1` today) lets the filename channel's rank-1 hit survive fusion on file-name queries, without touching any other class. |
| Gate(s) | ADR-0085 G1–G6 (pre-registered in `S2.1`, commit `58194def`); methodology §3.1, §5.5 Q2, §6 |
| Decision | **Not adopted.** Every arm passes G1–G4 and fails G5: on the `sdc-smoke-v1` `code_enabled` guard set, a code query loses Success@1 at every weight (two at `w ≥ 4`). No arm is eligible, so G6 and the `rr512` pair have no selected arm to measure. The `Navigational` row stays `1 : 1 : 1`. |
| Commit | `58194def` (plan branch; the `S2.1` commit) |
| Config hash | `e1`: `dfdfe96ebae5f1fef2e94fc7b48f87fc3ac399c8a6245fad8b913543f4d3ddeb` (shipped default, `configs/e1.json`); arms: `f75969e3` (w2), `14614b23` (w4), `5707f7ca` (w8), `67123885` (w16), `fbe5fb72` (w32) |
| Hardware tier | T2 (development machine, CPU only); quality only, no latency claim (G6 not reached) |

## 1. Setup

- **Procedure:** exactly [`commands.md`](commands.md), as committed in `S2.1` before any arm ran. One `seeky-bench` release binary (SHA-256 `7a59069a…9034`) built from the plan branch; every run (`e1`, `e1b`, five arms) builds its own six fresh indexes from SDC trees stamped with their declared dates (SPEC-0003-R40).
- **Datasets (`dev` only, ADR-0047):** `sdc-s` with `sdc-v3` (168 default, 38 `code_enabled`); `sdc-smoke` with `sdc-smoke-v1` (40 default, 5 `code_enabled`); `code-semantic-distill` with `code-semantic-distill-v1` (28, `code_enabled`); `sdc-context-dev` with `sdc-context-dev-v1` (48).
- **Systems:** `e1` = shipped default (`prog-final` ranking of ADR-0083); `nav-w{2,4,8,16,32}` = `e1` with `fusion.class_weights.navigational.filename` set to `w`, nothing else changed ([`configs/`](configs/)).
- **Class membership:** [`classes/`](classes/), measured from each `e1` index's extension set in `S2.1` (plan D5): `Navigational` 29 / 7 / 8 / 3 / 4 / 0 for `sdc-v3` default / `code_enabled` / smoke default / smoke `code_enabled` / `code-semantic-distill` / `sdc-context-dev`.
- **Populations:** each gate reads the queries in that set's TSV. `eval --code-enabled` also lists the other configuration's queries (`sdc-v3`: 206 = 168 + 38); those are reported as informational only (plan D6) and carry all nine metrics at 0 in every run.
- **Statistics:** subset, category and slice CIs are paired percentile bootstraps over the queries (10,000 resamples, seed `20261208`), computed from [`raw-results/per-query-metrics.json`](raw-results/per-query-metrics.json). Overall p-values come from `seeky-bench compare` (two-sided paired randomization, Holm across the five arms; [`raw-results/compare-sdc-v3-e1-vs-arms.json`](raw-results/compare-sdc-v3-e1-vs-arms.json)).

## 2. Results

### Determinism control (`e1` vs `e1b`)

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
| `nav-w2` | +0.71 [+0.22, +1.32] | 0.0076 | 0.0076 | +0.81 | 0.0120 |
| `nav-w4` | +1.38 [+0.65, +2.27] | 0.0002 | 0.0010 | +1.51 | 0.0015 |
| `nav-w8` | +2.03 [+0.86, +3.55] | 0.0003 | 0.0012 | +2.43 | 0.0020 |
| `nav-w16` | +2.10 [+0.77, +3.74] | 0.0013 | 0.0039 | +2.60 | 0.0066 |
| `nav-w32` | +2.10 [+0.69, +3.80] | 0.0030 | 0.0060 | +2.61 | 0.0066 |

### Gates per arm

| Arm | G1 `Navigational` subset (29) Δ [95% CI] | G2 overall Δ [95% CI]; worst category / slice | G3 | G4 smoke Δ; `filename_partial` / `mixed_semantic_metadata` | G5 guard subsets Δ (v3 code / smoke code / csd) | G5 per-query losses | Verdict |
|---|---|---|---|---|---|---|---|
| `nav-w2` | +4.13 [+1.47, +7.16] pass | +0.71 [+0.21, +1.32]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +0.99; +7.92 / +0.00 pass | +6.04 / -12.30 / +0.00 | `q-sdc-smoke-v1-000002` **fail** | fails G5 |
| `nav-w4` | +8.00 [+4.39, +12.02] pass | +1.38 [+0.64, +2.25]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +1.10; +8.77 / +0.00 pass | +5.33 / -28.97 / +0.00 | `q-sdc-smoke-v1-000002`, `q-sdc-smoke-v1-000005` **fail** | fails G5 |
| `nav-w8` | +11.77 [+5.85, +19.31] pass | +2.03 [+0.86, +3.48]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +1.30; +10.37 / +0.00 pass | +5.52 / -33.33 / +0.00 | `q-sdc-smoke-v1-000002`, `q-sdc-smoke-v1-000005` **fail** | fails G5 |
| `nav-w16` | +12.14 [+5.26, +20.34] pass | +2.10 [+0.80, +3.69]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +1.30; +10.37 / +0.00 pass | +5.47 / -33.33 / +0.00 | `q-sdc-smoke-v1-000002`, `q-sdc-smoke-v1-000005` **fail** | fails G5 |
| `nav-w32` | +12.15 [+4.69, +20.67] pass | +2.10 [+0.72, +3.79]; +0.00 / +0.00 pass | 0 non-`Navigational` changes pass | +1.30; +10.37 / +0.00 pass | +5.42 / -33.33 / +0.00 | `q-sdc-smoke-v1-000002`, `q-sdc-smoke-v1-000005` **fail** | fails G5 |

### Overall and `Navigational`-subset nDCG@10 per set (Δ against `e1`, paired bootstrap 95% CI)

| Set and configuration | n / `Navigational` | `e1` all | `w2` Δ all | `w4` Δ all | `w8` Δ all | `w16` Δ all | `w32` Δ all | `e1` subset | `w2` Δ subset | `w4` Δ subset | `w8` Δ subset | `w16` Δ subset | `w32` Δ subset |
|---|---|---:|---|---|---|---|---|---:|---|---|---|---|---|
| `sdc-v3` dev, default | 168 / 29 | 80.10 | +0.71 [+0.21, +1.32] | +1.38 [+0.64, +2.25] | +2.03 [+0.86, +3.48] | +2.10 [+0.80, +3.69] | +2.10 [+0.72, +3.79] | 66.13 | +4.13 [+1.47, +7.16] | +8.00 [+4.39, +12.02] | +11.77 [+5.85, +19.31] | +12.14 [+5.26, +20.34] | +12.15 [+4.69, +20.67] |
| `sdc-v3` dev, `code_enabled` | 38 / 7 | 98.32 | +1.11 [+0.00, +3.01] | +0.98 [+0.00, +2.62] | +1.02 [+0.00, +2.69] | +1.01 [+0.00, +2.67] | +1.00 [+0.00, +2.64] | 90.87 | +6.04 [+0.00, +14.58] | +5.33 [+0.00, +12.45] | +5.52 [+0.00, +12.99] | +5.47 [+0.00, +12.90] | +5.42 [+0.00, +12.80] |
| `sdc-smoke-v1` dev, default | 40 / 8 | 70.96 | +0.99 [+0.00, +2.90] | +1.10 [+0.00, +3.11] | +1.30 [+0.00, +3.52] | +1.30 [+0.00, +3.52] | +1.30 [+0.00, +3.52] | 93.52 | +4.95 [+0.00, +14.18] | +5.48 [+0.00, +14.71] | +6.48 [+0.00, +15.71] | +6.48 [+0.00, +15.71] | +6.48 [+0.00, +15.71] |
| `sdc-smoke-v1` dev, `code_enabled` | 5 / 3 | 100.00 | -7.38 [-22.14, +0.00] | -17.38 [-37.38, +0.00] | -20.00 [-40.00, +0.00] | -20.00 [-40.00, +0.00] | -20.00 [-40.00, +0.00] | 100.00 | -12.30 [-36.91, +0.00] | -28.97 [-50.00, +0.00] | -33.33 [-50.00, +0.00] | -33.33 [-50.00, +0.00] | -33.33 [-50.00, +0.00] |
| `code-semantic-distill-v1` dev | 28 / 4 | 95.11 | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | 100.00 | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] |
| `sdc-context-dev-v1` dev, default | 48 / 0 | 82.84 | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | +0.00 [+0.00, +0.00] | — | — | — | — | — | — |

### `sdc-v3` dev default: per category and language slice (Δ nDCG@10 against `e1`)

| Slice (n) | `e1` | `w2` | `w4` | `w8` | `w16` | `w32` |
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

| Set | Query | Category | `e1` | `w2` | `w4` | `w8` | `w16` | `w32` |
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
| sdc-v3-code | `q-sdc-v1-000001` | code_search | 0.535 (1) | 0.833 (1) | 0.784 (1) | 0.784 (1) | 0.781 (1) | 0.777 (1) |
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
| sdc-smoke-code | `q-sdc-smoke-v1-000002` | code_search | 1.000 (1) | 0.631 (0) | 0.500 (0) | 0.500 (0) | 0.500 (0) | 0.500 (0) |
| sdc-smoke-code | `q-sdc-smoke-v1-000005` | code_search | 1.000 (1) | 1.000 (1) | 0.631 (0) | 0.500 (0) | 0.500 (0) | 0.500 (0) |
| csd | `q-code-distill-0027` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| csd | `q-code-distill-0028` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| csd | `q-code-distill-0029` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |
| csd | `q-code-distill-0030` | code_search | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) | 1.000 (1) |

### Queries of the other configuration scored in the same run (informational)

| Set and configuration | Extra queries | Changed in any metric (`w2` / `w4` / `w8` / `w16` / `w32`) |
|---|---:|---|
| `sdc-v3` dev, `code_enabled` | 168 | 0 / 0 / 0 / 0 / 0 |
| `sdc-smoke-v1` dev, `code_enabled` | 40 | 0 / 0 / 0 / 0 / 0 |

## 3. Analysis

### Why every arm fails G5

The three `Navigational` queries of the `sdc-smoke-v1` `code_enabled` guard set are code terms that the analyzer classes `Navigational` by token shape (snake_case), the risk population ADR-0085 named:

| Query | Text | Relevant file |
|---|---|---|
| `q-sdc-smoke-v1-000001` | `sql index maintenance module 1 cluster_id HAVING COUNT(*) > 1` | `Index maintenance module 1.sql` |
| `q-sdc-smoke-v1-000002` | `go package main func extraction_pipeline_helper_2_002Sum` | `Extraction pipeline helper 2.go` |
| `q-sdc-smoke-v1-000005` | `go package main func index_maintenance_module_5_005Clamp` | `Index maintenance module 5.go` |

The corpus has many files with the same stem (`Extraction pipeline helper 7.go`, `… 8.go`, `Index maintenance module 16.go`, `… 20.go`). A filename-only run on the same index (`only-filename.json` of the [baseline report](../2026-12-08-declared-mtime-baseline/report.md), same binary) ranks them:

| Query | Filename-only rank 1 | rank 2 | rank of the relevant file |
|---|---|---|---:|
| `q-sdc-smoke-v1-000002` | `doc-code-008` (helper 8) | `doc-code-007` (helper 7) | 3 |
| `q-sdc-smoke-v1-000005` | `doc-code-016` (module 16) | `doc-code-020` (module 20) | 3 |

The number embedded in the identifier (`…_2_002Sum`, `…_5_005Clamp`) does not decide the filename order among same-stem files, so the filename channel ranks a sibling first. At `w = 1` lexical and dense carry the body match and the relevant file wins narrowly (`e1` fused scores `1.000` against `0.995` for `q-…-000002`). Any `w ≥ 2` lets the sibling's filename rank 1 overturn that margin; from `w = 8` on, both queries end at nDCG@10 0.500 with Success@1 lost. `q-sdc-smoke-v1-000001` (`module 1`, where the number is a separate token) is unaffected.

The `sdc-v3` `code_enabled` guard subset (7) improves at every weight (+5.4 to +6.0), and `code-semantic-distill` (4) is unchanged, so the failure is one query shape: a code identifier that embeds the file's number, among siblings with the same stem. The G5 rule ("no subset query loses Success@1") was set before the sweep for exactly this risk, and the decision follows it.

### What the arms would have bought

On the tuning set the gain is large and concentrated where the baseline report located the loss: `filename_partial` 24.47 → 44.80 at `w = 16` (+20.33) and `mixed_semantic_metadata` +7.14; the `Navigational` subset +12.14 [+5.26, +20.34]; overall +2.10 [+0.80, +3.69], Holm p = 0.004. The confirmation set agrees in sign (smoke default +1.30; its `Navigational` subset 93.52 → 100.00 from `w = 8`). Gains flatten above `w = 8`. Every non-`Navigational` query in all six sets is identical in all nine metrics for every arm (G3 needed no adjudication), as the class-row design predicts.

### Determinism and a cross-tree note

`e1` and `e1b` differ in no (query, metric) pair (above). The `sdc-v3` E1 of the baseline report (`80.09`) and this `e1` (`80.10`) differ on three queries (`q-sdc-v1-000612` 0.987 → 1.000, `q-sdc-v1-000778` 0.775 → 0.772, `q-sdc-v1-000973` 0.261 → 0.260; macro +0.005). The baseline report's binary reproduces this report's number on a copy of this sweep's `e1b` index, so the difference is the index, not the binary: the baseline indexed another on-disk copy of the `sdc-s` tree (same corpus hash, same declared dates, different location). Every arm here is compared with `e1` built from the same tree, binary, and procedure.

### Exploratory status

29, 8, 7, 3 and 4 `Navigational` queries; the `sdc-v3` and smoke `Navigational` queries are template-generated. Decided on `dev` only, no held-out confirmation (ADR-0047). The guard failure rests on two queries of a 5-query set; it is a pre-registered veto, not an estimate.

## 4. Decision and follow-ups

- **Decision:** not adopted (ADR-0085 outcome). `FusionConfig::default()` is unchanged; no `smoke-rebaseline`.
- **G6 / `rr512`:** not run. Both are defined for the selected arm, and no arm is eligible.
- **Follow-up 1 (filename scoring of embedded numbers):** make the `Scored` filename channel use a number embedded in a code identifier (`…_2_002Sum`) against same-stem siblings, or stop the snake_case shape alone from making a code query `Navigational` when the `code_enabled` configuration is on. Either removes the observed veto; the sweep's arms (`w = 4` or `8`) can then be re-run against the same pre-registered gates.
- **Follow-up 2 (alternatives rejected for now in ADR-0085):** a per-retriever RRF `k` for the filename channel in `Navigational`; exact-stem pinning stays rejected.
- Plan D4 (ADR-0083 Q2 on `sdc-context-dev` with declared dates) and the `cross_language` fusion gap of the baseline report are unchanged by this sweep.
