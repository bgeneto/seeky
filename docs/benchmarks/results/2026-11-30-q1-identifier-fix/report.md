# 2026-11-30 - Q1 identifier repair on `sdc-v2` dev

| Field | Value |
|---|---|
| Judgment set | `sdc-v2` dev |
| Corpus hash | `3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4` |
| Baseline | B0 `b0-poc-cpu` on the same index, commit `4b96cdb` |
| Candidate | `b0-poc-cpu` after the identifier repair, commit `a5082be` |
| Index | the same B0 index for both runs; only the code differs |
| Evaluated queries | 226 of 264 (38 `code_enabled`, 18 filtered; see the B0 report) |

This report has **no held-out confirmation**: release 1.0 decides on the `sdc-v2` `dev` split and the SDC `test` split stays sealed ([ADR-0047](../../adr/0047-release-1-0-decides-on-dev.md)).

## 1. Headline

Paired bootstrap over the same 226 queries, seed `seeky-eval-v1`; a CI that
spans zero is a tie.

| Metric | Delta (points) | 95 % CI | Holm p | Significance |
|---|---:|---|---:|---|
| Weighted nDCG@10 (primary) | +11.48 | [+7.82, +15.26] | 0.0001 | significant |
| nDCG@10 (macro) | +11.21 | [+7.15, +15.21] | 0.0001 | significant |
| MRR@10 | +12.38 | [+7.75, +16.92] | 0.0001 | significant |
| Success@1 | +13.72 | [+8.41, +19.03] | 0.0001 | significant |
| Recall@100 | -0.48 | [-1.45, +0.00] | 0.5054 | notsignificant |

Weighted nDCG@10 is **45.66** after the
repair and **34.19** before it.

## 2. Per-category nDCG@10

| Category | n | B0 | After | Delta (points) | Q2 (< -2.0) |
|---|---:|---:|---:|---:|---|
| `conceptual` | 15 | 61.80 | 61.80 | +0.00 |  |
| `cross_language` | 21 | 45.07 | 45.07 | +0.00 |  |
| `exact_identifier` | 40 | 30.04 | 47.77 | +17.72 |  |
| `exploratory` | 7 | 64.30 | 64.30 | +0.00 |  |
| `filename_partial` | 28 | 14.00 | 14.00 | +0.00 |  |
| `known_item` | 41 | 22.55 | 50.43 | +27.88 |  |
| `mixed_semantic_metadata` | 29 | 33.83 | 33.83 | +0.00 |  |
| `needle_in_haystack` | 45 | 46.40 | 61.53 | +15.13 |  |

## 3. What changed and why it is safe

The analyzer assigns identifier-bearing queries to the `Identifier` class,
but the lexical query built an optional `OR` over every key, so a document
holding only the common terms and a recent filename could outrank the exact
match. `query::lexical_query_for` now requires the identifier tokens as exact
`AND` terms while keeping the context terms optional; a non-identifier query
keeps the as-built form byte for byte. No fusion, diversity, candidate-depth
or config default moved.

The targeted categories move with the fix (`exact_identifier`,
`known_item`); Recall@100 is a tie, which is the point: the exact document was
already retrieved and is now ranked first, not newly found.

## 4. Not decided here

The two candidate arms (MMR `min_rel_ratio` 0 and identifier-emphasis
fusion) were indexed and evaluated, but both harness runs refused with
`INSUFFICIENT_DEPTH: q-sdc-v1-000195 returned 92 hits below the 100 cutoff`,
while the default on a fresh index at the same depth returns 100+. The guard
is right to refuse a truncated Recall@100, but a query that legitimately has
fewer than 100 distinct documents (dedupe on a full-coverage index) should
score with that metric marked unavailable, not abort the run. No candidate
evidence exists, so both defaults stay (`min_rel_ratio` 0.25, `rrf` k=60);
the harness fix and the re-run are queued (D-0138).

## 5. Reproduction

```powershell
seeky-bench index --corpus sdc-s --config tools\seeky-bench\configs\b0-poc-cpu.json --data-dir <dir> --output <dir> --fresh
seeky-bench eval  --corpus sdc-s --split dev --config tools\seeky-bench\configs\b0-poc-cpu.json --data-dir <dir> --output <dir> --judgment-set sdc-v2 --system-id q1-default --limit 100 --seed seeky-eval-v1
seeky-bench compare --baseline <B0 results.json> --candidate <results.json> --output <dir> --seed seeky-eval-v1
```

## 6. Follow-up (2026-11-30)

The short-list guard that refused the two candidate arms was fixed in
`e804690` (SPEC-0003 §5.3), and the re-run is in
[`2026-11-30-q1-candidates/report.md`](../2026-11-30-q1-candidates/report.md).
On the new index, MMR 0.25 lost 1.74 points to off; the identifier-emphasis
fusion gained 4.87 but is **not adopted** (ADR-0035 decision 3's conditions
and the cross-lingual blocker). [ADR-0051](../../adr/0051-progressive-ranking-default.md)
sets the 1.0 progressive default to **rrf + MMR off**. The same report records
the new-index cross-lingual regression that the 1.0 Q2 gate still has to
resolve.

