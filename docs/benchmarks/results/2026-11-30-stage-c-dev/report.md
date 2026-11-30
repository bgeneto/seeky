# 2026-11-30 - Stage C dev confirmation of the 1.0 default stack

| Field | Value |
|---|---|
| Dataset | `sdc-v2` dev (the deciding split) |
| Embedder | `bekko-embedding-v1-a8m@c721113d` (ADR-0043, provisional) |
| Stack | FTS5 `uniform` + filename + dense + RRF k=60 + dedupe + MMR 0.25 |
| Evaluated queries | 226 of 264 (38 `code_enabled`, 18 filtered, as in B0) |
| Held-out confirmation | **none** (ADR-0047: `test` stays sealed) |

This report has **no held-out confirmation**: release 1.0 decides on the
`sdc-v2` `dev` split and the SDC `test` split stays sealed
([ADR-0047](../../adr/0047-release-1-0-decides-on-dev.md)).

## 1. Absolute quality

| System | Weighted nDCG@10 | Note |
|---|---:|---|
| BM25-only (B0) | 28.98 | lexical control |
| Dense-only, `bekko-a8m` (B0) | 33.34 | embedding control |
| **Default stack, `bekko-a8m`** | **45.66** | this run |

## 2. Per-category nDCG@10 (default stack)

| Category | n | nDCG@10 |
|---|---:|---:|
| `conceptual` | 15 | 61.80 |
| `cross_language` | 21 | 45.07 |
| `exact_identifier` | 40 | 47.77 |
| `exploratory` | 7 | 64.30 |
| `filename_partial` | 28 | 14.00 |
| `known_item` | 41 | 50.43 |
| `mixed_semantic_metadata` | 29 | 33.83 |
| `needle_in_haystack` | 45 | 61.53 |

Q2 also covers the language slices (methodology §5.5). Against B0 the same
stack moves `pt` +15.03, `en` +12.88, `other` +11.39 and cross-lingual 0.00,
while the **non-Latin slice (n = 11) falls 4.89 points** (47.99 → 43.10). This
run does not produce a paired CI for an 11-query slice, so the fall is
**disclosed as a finding, not claimed as a regression**; it needs a paired
slice bootstrap before Q2 can be called met on languages. The category bound
(no category below −2.0) is met.

## 3. The embedder choice

Stage A ranked the three compact finalists `bekko-a25m` 67.54,
`bekko-a8m` 66.89 and `granite-97m-r2` 63.24 (a 4.30-point spread; the 1.3-point
band belongs to the mid-tier/leading-five table, not to these three). Stage B
deployed them through ORT with parity (cosine 0.9999-1.0000, R@100
0.9885-0.9988) and measured `bekko-a8m` ahead on `beir-scifact` (71.99 vs 66.42
and 65.54 nDCG@10), with the lowest peak RSS (885.5 MB) and the smallest pack.
ADR-0043 selected `bekko-a8m` on that deployed evidence. The B1 stack (structured extraction + `bekko-a8m` + RRF) measured +5.15
weighted points [+2.43, +8.04] over B0 on `sdc-v1` dev; it is not an isolated
embedder ablation, and this report does not claim one.

The two challengers were **not re-run on `sdc-v2` dev** in this window: their
deployed ORT packs from the Stage B workspace are not retained locally, and
the public-set index path (`mldr-pt`) is missing its `files_root` in this
checkout. Their Stage A/B evidence is **not** a tie and does not support a change: the
Stage A macro leader (`a25m`) lost 6.6 deployed points to `bekko-a8m` on
`beir-scifact`, and no challenger was re-run on `dev`. With no `dev` evidence
for a challenger, the current default stands (methodology §6: a difference
inside the CI is a tie; here there is no different evidence to prefer). Re-running them is a re-embedding decision
only if a later pack is built and measured; nothing in this report claims it
was.

## 4. Decision

The 1.0 default stack is confirmed on `dev` as measured above: lexical FTS5
with the `uniform` analyzer (D-0131), the filename channel, the dense channel
with `bekko-a8m`, RRF k=60 (ADR-0035), dedupe, and MMR lambda 0.8 /
`min_rel_ratio` 0.25. No value changes in this run. ADR-0048 records the
confirmation; the held-out confirmation does not exist by design (ADR-0047).

## 5. Reproduction

```powershell
seeky-bench eval --corpus sdc-s --split dev --judgment-set sdc-v2 `
  --config tools\seeky-bench\configs\b0-poc-cpu.json `
  --data-dir <B0 index> --output <dir> --system-id stage-c-bekko-a8m --limit 100 --seed seeky-eval-v1
```

The B0 comparisons are in `../2026-11-30-sdc-v2-b0/report.md`; the
identifier repair and its paired delta are in
`../2026-11-30-q1-identifier-fix/report.md`.

