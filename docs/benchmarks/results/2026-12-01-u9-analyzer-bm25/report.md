# 2026-12-01 — U9: `AnalyzerRouting` (WP-3.9) and BM25 `k1`/`b` (WP-4.6) on `sdc-v3` dev

| Field | Value |
|---|---|
| Work package / spec | WP-3.9 / WP-4.6 / SPEC-0008-R15–R16 / ADR-0030 / ADR-0046 |
| Dataset | `sdc-v3` dev (`0.00%` unjudged@10; 168 default-configuration queries) |
| Corpus / index | `sdc-s`, 8,110 documents / 8,344 chunks (structured extractor, ADR-0044) |
| Stack | ADR-0054 progressive default (`u0b-cand-b`, `bekko-a8m`, ORT 1.32.0) |
| Held-out confirmation | **none** (ADR-0047: `test` stays sealed) |

## 1. WP-3.9 `AnalyzerRouting` (`SEEKY_ANALYZER_POLICY=by-document-language`)

| Arm (`sdc-v3` dev, `0.00%` unjudged) | Weighted nDCG@10 | Delta | 95% CI | `pt` | `en` | `cross_lingual` | `other` | `MRR@10` |
|---|---:|---:|---|---:|---:|---:|---:|---:|
| `adr0054-default` (`uniform`) | 60.85 | — | — | 66.99 | 62.99 | 29.41 | 72.94 | 69.21 |
| `u9-analyzer-routed` (`by-document-language`) | 60.85 | **0.00** | [+0.00, +0.00] | 66.99 | 62.99 | 29.41 | 72.94 | 69.21 |

**Finding:** `by-document-language` is byte-identical to `uniform` on mixed-language `sdc-s` (0.00 delta), confirming the SPEC-0008-R15 mixed-corpus neutrality invariant. `uniform` stays the shipped default (D-0131).

## 2. WP-4.6 BM25 `k1`/`b` tuning

Running `u9-bm25-k09-b04` (`bm25_k1 = 0.9, bm25_b = 0.4`) against SQLite FTS5
failed closed as designed by [ADR-0046](../../adr/0046-bm25-parameters-with-the-query.md):
`index error: BM25 parameters are invalid or unsupported for this query`.
SQLite FTS5's built-in `bm25()` auxiliary function supports only `k1 = 1.2,
b = 0.75`. BM25 parameter tuning is therefore structurally N/A on the 1.0
SQLite FTS5 backend (`k1 = 1.2, b = 0.75` stays fixed).
