# 2026-12-08 — sdc-s: cross-language fusion gate study

| Field | Value |
|---|---|
| Plan | `2026-12-08-cross-language-fusion` (S1.2, S1.3) |
| Hypothesis | A per-query rule recovers ≥ 10 nDCG@10 points on cross-language queries without costing monolingual sets more than 1 point. |
| Gate(s) | Selection rule of the plan: half A of `sdc-xlang-dev-v1` ≥ +10.0 with the CI above 0; every monolingual dev set ≥ −1.0 with the CI including 0. |
| Decision | **No candidate passes.** The default (ADR-0086) is unchanged and no ADR is written. |
| Commit | `28f4bdf7` (`seeky-bench` built at `377767da`; engine code unchanged) |
| Hardware tier | not measured (quality only; no runtime change) |

## 1. Setup

- **Systems, per set, all `seeky-bench eval` on the dev split:**
  - lexical only and dense only (`2026-12-08-declared-mtime-baseline/configs`);
  - fused, the default `nav-w4` (ADR-0086);
  - `nolex`: the same config with the lexical weight 0 in every class (`configs/nolex.json` here), on its own index, because the index records the config hash.
- **Sets:**
  - `sdc-xlang-dev-v1`, **half A only** (86 queries). Half B was not read.
  - The monolingual sets, whole dev splits: `sdc-v3` (168 queries scored), `sdc-v1` (322), `sdc-smoke-v1` (40), and `sdc-context-dev-v1` (48). The `code_enabled` queries are not scored without `--code-enabled` and stay out.
- **Candidates** (definitions in `docs/plans/2026-12-08-cross-language-fusion/gate_study.py`):
  - C1, C1L, C3, and C5 choose per query between the `fused` and `nolex` engine runs, so their scores are exact.
  - C2 and C4 rerank the saved fused run and are approximations.
  - The script reproduces `seeky-eval`'s per-query fused nDCG@10 to 1e-9 before scoring.
- **Query language:** the query file's declared language, an upper bound for an identifier. C1L uses the lexical top 10's dominant language instead and needs no identifier.
- CIs: 95 %, paired bootstrap, 10,000 resamples, seed 7. Values are nDCG@10 × 100, each a change against fused.

## 2. Results

### Quality

| Candidate | xlang half A (86) | sdc-v3 | sdc-v1 | sdc-smoke-v1 | sdc-context-dev-v1 | Passes |
|---|---|---|---|---|---|---|
| fused (nDCG@10) | 19.34 | 81.48 | 68.68 | 72.06 | 82.84 | — |
| dense only | +17.75 (14.20, 21.57) | −44.66 | −34.62 | −8.65 | −0.11 | no |
| C1: dense top-10 language ≠ query language → `nolex` | **+13.31 (9.53, 17.43)** | −5.64 (−9.88, −1.90) | −3.76 (−6.16, −1.61) | −1.44 (−5.43, 2.51) | +0.93 | no |
| C1L: as C1, lexical-dominant language as the query's | +13.31 (9.53, 17.43) | −5.64 (−9.88, −1.90) | −3.76 (−6.16, −1.60) | −1.44 | +1.35 | no |
| C3: C1 and no lexical/dense top-10 overlap | +6.61 (3.87, 9.75) | −5.90 (−10.03, −2.29) | −4.03 (−6.38, −1.94) | +0.56 | 0.00 | no |
| C5: C1, ≥ 7/10 dense in that language, lexical top 10 in the query's language | +9.66 (6.43, 13.23) | −2.46 (−5.66, 0.35) | −2.30 (−4.16, −0.66) | +0.50 | +1.49 | no |
| C2 (approx.): C1-flagged, dense's language first | +18.30 (13.15, 23.78) | −7.58 | −5.50 | −8.56 | −11.28 | no |
| C4 (approx.): drop lexical-only hits in languages absent from dense top 10 | 0.00 | −1.19 | −0.62 | 0.00 | 0.00 | no |

How many queries each gate fires on (xlang A / v3 / v1 / smoke / context):

| Gate | Flagged |
|---|---|
| C1 | 44 / 23 / 46 / 9 / 20 |
| C3 | 28 / 15 / 27 / 1 / 0 |
| C5 | 35 / 11 / 22 / 2 / 10 |

### Performance

Not measured; no candidate reached the engine.

## 3. Analysis

- **Removing the lexical channel does recover cross-language queries.** On the flagged queries, `nolex` gives back most of the dense advantage: C1 recovers +13.3 of the +17.8 that dense alone shows.
- **The cost is the gate.** Every gate fires on the monolingual sets too, and there the lexical channel is what makes fused beat dense by 35–45 points. A dense top 10 in another language is common for monolingual queries: the multilingual embedder ranks translations of the right template high. "Dense looks foreign" is therefore a poor cross-language signal.
- **Tightening the gate trades recall for safety at the same rate.** C5 roughly halves the monolingual cost (−2.3 on `sdc-v1`, still outside the CI) and also drops the gain below 10. No point on that curve meets both thresholds.
- **Acting on documents does not help.** The wrong-language documents are in the dense ranking too, so C4 removes nothing. Putting dense's language first (C2) hurts mixed libraries badly (`sdc-context-dev-v1` −11.3).

## 4. Decision and follow-ups

- **Decision:** no candidate passes. The plan closes after Wave 1, and Waves 2–3 are dropped. ADR-0086 stays the default and no ADR-0089 is written.
- **Follow-up idea, not started:** a signal from the query's own terms instead of from the rankings. A query term whose lexical postings fall almost only in the other language suggests the user wants that language, as the anchor cities do in SDC. That signal is costly at query time, and SDC's anchoring may flatter it, so it needs its own plan and a second, non-SDC set before anyone trusts it.

## 5. Reproduction

- Runs: `seeky-bench eval --corpus <corpus> --split dev --judgment-set <set> --config <config> --data-dir <index> --output <dir>/<set>-<system>`, for each system above. `nolex` uses `configs/nolex.json` on an index built with it.
- Scoring: `python docs/plans/2026-12-08-cross-language-fusion/gate_study.py --runs <dir> --output <json>`.
