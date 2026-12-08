## Summary

Two changes, from plan [`2026-12-08-declared-mtimes-and-navigational-fusion`](docs/plans/2026-12-08-declared-mtimes-and-navigational-fusion/plan.md):

**Wave 1, benchmark integrity.** The SDC trees used on the development machine and in CI carried one pinned mtime (2020-01-01) instead of each file's declared `modified_at`. That left every date-windowed query unanswerable, and the published numbers were measuring the tree rather than the engine.
- `seeky-bench index` now refuses such a tree (SPEC-0003-R40, `CORPUS_MTIME_MISMATCH`, exit 3).
- `python -m sdc_generator stamp-mtimes` restores the dates.
- The CI smoke gate stamps both checkouts.
- The corrected `sdc-v3` dev baseline of the shipped default is 80.09 nDCG@10 (70.48 on the pinned tree).

**Wave 2, a pre-registered sweep of the `Navigational` filename fusion weight** (ADR-0085). The result is **not adopted**. All five arms (w = 2…32) pass G1–G4:
- the `sdc-v3` dev `Navigational` subset gains up to +12.15 and overall up to +2.10 nDCG@10, with Holm-adjusted p ≤ 0.0076;
- no non-`Navigational` query changes.

They all fail the G5 code guard. On the `sdc-smoke-v1` `code_enabled` set, code identifiers that embed the file's number (`…_2_002Sum`) lose Success@1. The filename channel ranks a same-stem sibling first, and any larger weight lets that rank win fusion. **No engine default changes**, so no `smoke-rebaseline` is needed.

## Traceability

- Plan: `2026-12-08-declared-mtimes-and-navigational-fusion`; steps S1.1–S1.4 and S2.1–S2.4.
- Approved by the maintainer on 2026-12-08, after an external acceptance review (decision D3).
- Specs:
  - SPEC-0003 0.8: R40, Implemented.
  - SPEC-0004 0.9: §4.1 and R14 list `stamp-mtimes`.
  - SPEC-0010 0.8: R42 names ADR-0085.
- ADRs: **ADR-0085** (new; Accepted, outcome "not adopted"). The number was re-checked against `main` and the open plan branches; ADR-0084 is drafted on `plan/2026-12-06-preview-rendering-and-highlights`.
- Commits carry `Plan:` / `Step:` / `Refs:` trailers.

## Gates

- [x] Benchmark reports:
  - `docs/benchmarks/results/2026-12-08-declared-mtime-baseline/report.md` (corrected baseline, per-retriever table, retroactive Q2 check of ADR-0083);
  - `docs/benchmarks/results/2026-12-08-navigational-filename-weight/report.md` (G1–G5 for every arm, Holm, every `Navigational` query, the G5 mechanism).
- No ranking, latency, or memory change in the product: Wave 1 is tooling and CI, and Wave 2 changes no default.
- The nine 2026-12-07 reports carry an erratum: they were measured on pinned trees.

## Shared-file edits for the merger (AGENTS.md §4.6)

**`CHANGELOG.md`, under `Unreleased`:**

- **Benchmarks:** `seeky-bench index` refuses an SDC tree whose files do not carry their declared `modified_at` (`CORPUS_MTIME_MISMATCH`, exit 3), and `python -m sdc_generator stamp-mtimes --output <tree>` restores the dates after a checkout or copy. The CI smoke gate stamps them instead of pinning every file to 2020-01-01. The shipped default's corrected `sdc-v3` dev baseline is 80.09 nDCG@10 (70.48 on the pinned tree); see `docs/benchmarks/results/2026-12-08-declared-mtime-baseline/report.md`.
- **Ranking:** a pre-registered sweep of the `Navigational` filename fusion weight (ADR-0085) was not adopted: it fixes file-name queries but lets same-stem code files outrank the one a code identifier names. The default is unchanged; see `docs/benchmarks/results/2026-12-08-navigational-filename-weight/report.md`.

**`docs/adr/README.md`, new row after 0084 (or after 0083 if 0084 has not merged):**

```
| [0085](0085-navigational-filename-fusion-weight.md) | Pre-registered `Navigational` filename fusion weight sweep (not adopted; 0054 Navigational row unchanged) | Accepted (outcome fixed by the pre-registered rule of the maintainer-approved plan, 2026-12-08) |
```

**`docs/specs/README.md`, three rows:**

- SPEC-0003: version `0.8`; append "; v0.8 R40 Implemented (`index` refuses an SDC tree without its declared mtimes; plan `2026-12-08-declared-mtimes-and-navigational-fusion`)".
- SPEC-0004: append "; v0.9 lists `stamp-mtimes` in §4.1 and R14".
- SPEC-0010: version `0.8`; append "; v0.8 R42 names ADR-0085 (Navigational row sweep, not adopted)".

**`docs/plans/maintainer-queue.md`:** nothing. The physical-T1 G6 item applied only to an adopted weight.

## Follow-ups (not in this PR)

- **Filename scoring of embedded numbers.** Make the filename channel use the number inside a code identifier against same-stem siblings. Alternatively, stop a snake_case identifier alone from making a code query `Navigational`. Then re-run the same arms under a new pre-registration. The sweep shows `filename_partial` can go from 24.47 to about 44.8.
- **Plan D4.** Re-confirm ADR-0083's Q2 on `sdc-context-dev` with declared dates: its `pt` slice is −2.31 against pre-ADR-0083.
- **Cross-language fusion gap.** Dense-only scores 48.67 on `cross_language` against 27.44 fused.

## Checklist

- [x] Implements Accepted specs as amended (reviewed under ADR-0029 with the plan), plus tooling and docs
- [x] Tests written first:
  - 4 `stamp-mtimes` tests;
  - 5 `seeky-bench index` mtime tests (R40);
  - the SDC fixture stamps its declared date.
- [x] Green, logical commits with semantic messages and trailers; nothing of mine left uncommitted
- [x] rustfmt + Prettier, clippy `-D warnings` (with and without `hw-tests`), tests, `cargo deny`, TypeScript build, spec-tests and plan checks
- [x] Crate boundaries respected; no new dependency; no model or UI change
- [x] No document content, personal paths, or secrets

🤖 Generated with [Claude Code](https://claude.com/claude-code)
