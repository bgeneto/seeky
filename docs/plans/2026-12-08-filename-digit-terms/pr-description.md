## Summary

Plan [`2026-12-08-filename-digit-terms`](docs/plans/2026-12-08-filename-digit-terms/plan.md) makes two changes. Both are pre-registered in **ADR-0086**.

**1. One-character numeric filename terms (SPEC-0006 v0.16, R57).**
- **Problem.** The `Scored` filename parser dropped every one-character query token. In `…helper_2_002Sum`, the `2` that tells `helper 2` from `helper 7` / `12` never became a term, so the numbered siblings tied and the newest one won.
- **Change.** A single decimal digit is now an exact whole-token term. Other one-character tokens stay dropped.
- **Measured result.**
  - Every query on the six `dev` sets keeps the same values in all nine metrics.
  - In the filename channel alone, the two code queries that failed ADR-0085's G5 now get their file at rank 1 (it was rank 3).
  - The 100k filename channel p95 is 10.97 ms.

**2. `Navigational` filename fusion weight `4` (supersedes the ADR-0054 `Navigational` row).**
- **Re-run.** The ADR-0085 grid was re-run verbatim on the fixed scorer.
- **Gates.**
  - All five arms pass G1–G5, with Holm-adjusted p ≤ 0.0076.
  - The pre-registered rule selects `w = 4`, the smallest arm tied with the best.
  - `w = 4` passes G6: Hybrid cold S2 p95 26.60 ms against 26.66 ms, T1-emulated.
- **Effect on `sdc-v3` dev.**
  - Overall: +1.38 [+0.64, +2.25] nDCG@10.
  - `Navigational` subset: +8.00 [+4.39, +12.02].
  - `filename_partial`: +10.16. `mixed_semantic_metadata`: +6.68.
  - No other class changes, no category or language slice drops, and no guard-set query loses.

smoke-rebaseline: ADR-0086

The ranking default changes, so the default config hash moves to `1bd2f9e4…`. The smoke gate therefore needs the `smoke-rebaseline` label, which the maintainer applies.

## Traceability

- **Plan:** `2026-12-08-filename-digit-terms`, approved by the maintainer on 2026-12-08. Steps S1.1–S1.4 and S2.1–S2.4.
- **ADR-0086** (new): Accepted, with both outcomes fixed by its pre-registered rules.
- **Specs:**
  - SPEC-0006 v0.16: R57 amended; two new tests.
  - SPEC-0010 v0.9: R42 names ADR-0086 and the new test `default_fusion_navigational_row_matches_adr_0086`.
- **Reports:**
  - `docs/benchmarks/results/2026-12-08-filename-digit-terms/report.md` (Decision 1);
  - `docs/benchmarks/results/2026-12-08-navigational-filename-weight-rerun/report.md` (Decision 2);
  - `docs/benchmarks/results/2026-12-08-fusion-followups-diagnosis/report.md` (the diagnosis, already on `main`).

## Shared-file edits for the merger (AGENTS.md §4.6)

PR #201's shared-file edits did not reach `main`. They are repeated here, marked **(PR #201)**, together with this PR's own edits.

**`CHANGELOG.md`, under `Unreleased`:**

- **(PR #201) Benchmarks:**
  - `seeky-bench index` refuses an SDC tree whose files do not carry their declared `modified_at` (`CORPUS_MTIME_MISMATCH`, exit 3).
  - `python -m sdc_generator stamp-mtimes --output <tree>` restores the dates after a checkout or copy.
  - The CI smoke gate stamps the dates instead of pinning every file to 2020-01-01.
  - The shipped default's corrected `sdc-v3` dev baseline is 80.09 nDCG@10 (70.48 on the pinned tree); see `docs/benchmarks/results/2026-12-08-declared-mtime-baseline/report.md`.
- **Ranking:**
  - File-name searches rank the file you named higher: the `Navigational` filename fusion weight is now 4 (ADR-0086; +8.0 nDCG@10 on file-name queries of `sdc-v3` dev).
  - A single digit in a search now tells numbered files apart (`helper 2` vs `helper 12`).
  - The earlier attempt (ADR-0085) was not adopted.

**`docs/adr/README.md`, new rows after 0084 (or after 0083 if 0084 has not merged):**

```
| [0085](0085-navigational-filename-fusion-weight.md) | Pre-registered `Navigational` filename fusion weight sweep (not adopted; 0054 Navigational row unchanged) | Accepted (outcome fixed by the pre-registered rule of the maintainer-approved plan, 2026-12-08) |
| [0086](0086-filename-digit-terms-and-navigational-rerun.md) | One-character numeric filename terms (amends SPEC-0006-R57) and `Navigational` filename weight 4 (supersedes the 0054 Navigational row) | Accepted (both outcomes fixed by the pre-registered rules of the maintainer-approved plan, 2026-12-08) |
```

On row 0054, append "; Navigational row superseded by [0086](0086-filename-digit-terms-and-navigational-rerun.md)".

**`docs/specs/README.md`:**

- **(PR #201) SPEC-0003:** version `0.8`; append "; v0.8 R40 Implemented (`index` refuses an SDC tree without its declared mtimes; plan `2026-12-08-declared-mtimes-and-navigational-fusion`)".
- **(PR #201) SPEC-0004:** append "; v0.9 lists `stamp-mtimes` in §4.1 and R14".
- **SPEC-0006:** version `0.16`; append "; v0.16 R57 keeps one-character numeric query terms (ADR-0086)".
- **SPEC-0010:** version `0.9`; append "; v0.8 R42 names ADR-0085 (not adopted); v0.9 R42 names ADR-0086 (Navigational row `filename 4`)".

**`docs/plans/maintainer-queue.md`, new item:**

- **Navigational weight G6 on physical T1** (`2026-12-08-filename-digit-terms`, ADR-0086):
  - **Run** on a physical T1 machine with a verified quiet window:
    ```
    seeky-bench perf --corpus sdc-s --stage hybrid --query-cache cold --tier T1 --repetitions 30
    ```
    Do it for the pre-ADR-0086 default and the shipped default, back to back.
  - **Pass condition:** S2 p95 ≤ 1.10 × the old default.
  - **If it fails:** revert the `Navigational` row to `1 : 1 : 1`.
  - **Why it is queued:** the T1-emulated measurement was a pass (26.60 vs 26.66 ms), but it was not budget-eligible.

## Not verified

- Physical-T1 latency (queued, see above).
- Any held-out set: this is `dev` only, under ADR-0047.
- Free-form navigational queries. The `Navigational` populations are small (29, 8, 7, 3, 4) and template-generated.

## Follow-ups (not in this PR)

- **Cross-language fusion gap.** Dense alone beats fusion on all three `dev` sets (34 queries). Two query-time gates were screened and neither separates the class (diagnosis report §4). The next step is a larger, verified cross-language `dev` set.
- **Compact date numerals in file names** (`202610`) do not match a year term. Three `sdc-context-dev` queries are affected: too few for a rule (diagnosis report §2).

## Checklist

- [x] Implements the plan's ADR and spec amendments, accepted under the maintainer-approved plan.
- [x] Tests written first:
  - `filename_scorer_keeps_single_digit_terms_as_whole_tokens` and `default_fusion_navigational_row_matches_adr_0086` failed before their change;
  - `filename_scorer_still_drops_single_letter_terms`;
  - the folded-table parity query.
- [x] Green, logical commits with `Plan:` / `Step:` / `Refs:` trailers; nothing of mine left uncommitted.
- [x] rustfmt and Prettier; clippy `-D warnings` with and without `hw-tests`; tests; `cargo deny`; TypeScript build; spec-tests and plan checks.
- [x] Crate boundaries respected; no new dependency; no model or UI change.
- [x] No document content, personal paths, or secrets.

🤖 Generated with [Claude Code](https://claude.com/claude-code)
