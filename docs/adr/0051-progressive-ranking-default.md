# ADR-0051 — MMR is off in the 1.0 progressive default

- **Status:** Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029)
- **Date:** 2026-11-30
- **Supersedes:** the `diversity.enabled` initial value of
  [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) and the MMR part of the
  [ADR-0048](0048-1-0-default-stack-confirmed-on-dev.md) stack; the fusion
  default stays `rrf` (ADR-0003/ADR-0035), and the model decision stands.
- **Related:** [ADR-0035](0035-fusion-default.md),
  [ADR-0043](0043-default-text-embedding-model.md),
  [ADR-0047](0047-release-1-0-decides-on-dev.md),
  [ADR-0048](0048-1-0-default-stack-confirmed-on-dev.md), SPEC-0010
  R51–R57, [Q1 report](../benchmarks/results/2026-11-30-q1-candidates/report.md),
  [WP-4.9 report](../benchmarks/results/2026-11-29-mmr/report.md).

## Context

The 1.0 progressive default (`RankingConfig::default()`, used by the desktop
search view) enabled MMR with `min_rel_ratio = 0.25`, a provisional value from
WP-4.9. The v1 `search_with` path disables MMR
(`seeky_search::config::baseline_config`), so Stage C's 45.66 did not measure
the MMR default.

The Q1 candidate re-run on `sdc-v2` dev (226 queries, the new 8,110-document
index, `bekko-a8m`) measured the progressive default with the same corpus,
judgments, model, and index:

| Arm | Fusion | MMR | Weighted nDCG@10 |
|---|---|---|---:|
| old progressive default | rrf | 0.25 | 51.69 |
| **MMR off** | **rrf** | **off** | **53.43** |
| floor 0 | rrf | 0.00 | 53.43 |
| identifier-emphasis candidate | weighted | 0.25 | 56.56 |
| candidate + MMR off (not adopted) | weighted | off | 58.30 |

MMR 0.25 is **1.74 points worse** than off, with a paired 95 % CI
[0.82, 2.83] (Holm p 0.001), and **12.63 points worse** in
`mixed_semantic_metadata` [−18.61, −7.32]. Floor 0 is byte-identical to off
(same hits, nDCG, and duplicate rate 0.01834); the old floor's duplicate rate
is 0.01904. Every other category is within 0.05 points (exploratory −0.04),
inside the Q2 2.0-point bound.

The identifier-emphasis fusion is the largest measured lever (+4.87 over the
old default; +3.13 over rrf + MMR off), but this ADR does **not** adopt it:
ADR-0035 decision 3 requires the fusion winner to beat the best single
retriever, hold Q2 on every category and language, be confirmed on a second
fixed `dev` set, and show no S2 latency regression. The re-run does not
demonstrate the single-retriever, second-set, and S2 conditions on the new
index, and the new index has an open cross-lingual regression (45.07 → 24.63,
−20.44 [−31.37, −11.09]) that Q2 must resolve first. Keeping `rrf` avoids
superseding ADR-0003/ADR-0035 and leaves the candidate measured and ready for
that follow-up.

## Decision

- `DiversityConfig::default().enabled = false`; `lambda = 0.8`,
  `min_rel_ratio = 0.25`, `passages_per_document = 3`, and
  `fallback_similarity = jaccard_shingles` stay as values for when MMR is
  explicitly enabled.
- The fusion default stays `rrf` with equal weights and `k = 60`
  (ADR-0003/ADR-0035); the identifier-emphasis table remains available behind
  config and is not the 1.0 default.
- The v1 path and its goldens are unchanged; no index rebuild is required.

The measured default is rrf + MMR off: **53.43** weighted nDCG@10 on
`sdc-v2` dev, +1.74 over the old progressive default. The fusion candidate's
58.30 is recorded as evidence for the follow-up, not as the selected default.

## Consequences

- The schema-2 ranking config hash moves to
  `0365e03e1321d1aef792846ab09367a4a5734d583bb0f061fca598804cbae42e`.
  Because the engine snapshot embeds the ranking document even on the v1
  lexical path, the WP-1.8 smoke gate needs a **config-hash re-baseline** for
  this change: the PR carries `smoke-rebaseline: ADR-0051` and the maintainer
  applies the `smoke-rebaseline` label (`docs/benchmarks/smoke-gate-activation.md`
  §4). No budget value changes.
- P4: MMR off removes the MMR pass from the default query path; the direction
  is a pure work removal. An S3/S1–S6 run on the new default is a PERF QUEUE
  follow-up; this ADR makes no latency claim.
- The identifier-emphasis fusion, the cross-lingual retrieval route, and the
  new-index Q2 blocker remain follow-ups in the Q1 report and plan §16.
- No new dependency, model, dataset, or licence issue.

## Alternatives

- Keep MMR 0.25: −1.74 overall and −12.63 in a category, with no duplicate-rate
  benefit.
- Adopt floor 0: identical to off on every measured metric; off is simpler.
- Adopt identifier-emphasis fusion now: a larger gain but ADR-0035's conditions
  are not met on the new index, and the cross-lingual Q2 blocker is open.

## Revert

Supersede this ADR and set `DiversityConfig::default().enabled = true`; no
stored state or index format changes are involved.
