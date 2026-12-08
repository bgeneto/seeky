# Single-digit filename terms and the Navigational weight re-run

- **Status:** done
- **Owner:** claude-opus-5-5
- **Approved:** maintainer, 2026-12-08
- **Updated:** 2026-12-08
- **Branch:** `plan/filename-digit-terms`
- **Records:** `SPEC-0006` v0.16 (R57 amended: a one-character numeric query term is kept and matches only an equal whole token); `ADR-0086` (new; pre-registers the correctness fix and a re-run of the ADR-0085 `Navigational` weight grid; if an arm passes, supersedes the `ADR-0054` `Navigational` row only)

## Current state

- **Next:** none in this plan. The PR from `plan/filename-digit-terms` waits for review, the `smoke-rebaseline` label, and merge; whoever merges applies the shared-file edits in `pr-description.md` (including PR #201's, which did not reach `main`). Follow-ups: the cross-language set and gate (diagnosis report §4); compact date numerals in file names (§2).
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-store filename_scorer`
- **Notes for the next agent:**
  - Every SDC tree needs its declared mtimes (`stamp-mtimes`, SPEC-0003-R40) before `index`.
  - A ranking-config change changes the engine config snapshot hash: each arm needs its own index data directory.
  - Re-check the next free ADR number against `main` and the open plan branches before writing ADR-0086.

## Context and goal

ADR-0085 swept the `Navigational` filename fusion weight `w ∈ {2, 4, 8, 16, 32}`. Every arm passed G1–G4 (`sdc-v3` dev `Navigational` subset +4.13 to +12.15 nDCG@10, overall +0.71 to +2.10, Holm p ≤ 0.0076, no non-`Navigational` query changed). Every arm failed G5 on two `sdc-smoke-v1` `code_enabled` queries, so nothing was adopted.

The cause is a filename tokenizer rule, not the weight ([`2026-12-08-fusion-followups-diagnosis`](../../benchmarks/results/2026-12-08-fusion-followups-diagnosis/report.md) §3):

- `q-sdc-smoke-v1-000002` is `go package main func extraction_pipeline_helper_2_002Sum`; the relevant file is `Extraction pipeline helper 2.go`.
- `collect_scored_terms` (`crates/seeky-store/src/db.rs`) drops every query token shorter than two characters. The `2` that tells `helper 2` apart from `helper 7`, `8`, `10`, `12`, `19` never becomes a term.
- All `Extraction pipeline helper N` files then score the same, and the R57 tie-break (`modified DESC`) puts `helper 8` (2025-12-12) first and `helper 2` (2019-10-31) third.
- `q-sdc-smoke-v1-000005` (`…index_maintenance_module_5_005Clamp`, file `Index maintenance module 5.go`) fails the same way.

R57 already says "a numeric term only an equal token". The two-character floor exists to stop one-letter noise (`a`, `e`, `o`) from matching; it was never argued for digits, and a single digit is the most discriminating token in a numbered family of files (`Parte 1`, `Anexo 2`, `module 5`).

**Goal:** the `Scored` filename channel keeps one-character numeric query terms as exact whole-token terms. Then the five ADR-0085 arms are re-run under a new pre-registration with the same gates, so a `Navigational` weight is adopted if, and only if, it now passes.

## Scope and non-scope

- **In scope:**
  - `collect_scored_terms`: a one-character token that is all digits becomes an `Exact` term.
  - The `FoldedFilenameTable` path shares the parser, so it follows; its parity test covers it.
  - The R57 amendment.
  - ADR-0086 with two pre-registered decisions: the correctness fix, then the weight re-run.
  - Benchmark reports.
- **Not in scope:**
  - Single letters stay dropped.
  - `Substring` mode is unchanged: it is a frozen as-built matcher, and `baseline_config` keeps it.
  - Leading-zero equivalence (`002` = `2`).
  - Splitting compact date numerals such as `202610`: the diagnosis report §2 records three `sdc-context-dev` queries it affects, too few for a rule.
  - Any change to the query analyzer's class rules.
  - Other class rows.
  - `cross_language` (its own plan).

## Approach and rejected alternatives

**Wave 1 is the correctness fix.**
- It goes through ADR-0083's correctness-fix rule:
  - Q2 holds on the `sdc-v3` dev tuning set;
  - the overall point estimate is ≥ 0 on `sdc-v3` dev and on the confirmation sets `sdc-smoke-v1` dev and `sdc-context-dev-v1` dev.
- It also requires, as a precondition for Wave 2, that the two G5 queries rank their file first in the filename channel alone. This is a mechanism check, not a quality claim.

**Wave 2 re-runs the ADR-0085 protocol verbatim:**
- the grid, sets, class TSVs (re-derived from the new E1 indexes, as ADR-0085 did), gates G1–G6, the selection rule, the Holm family, the determinism control, and seed `20261208`;
- the new E1 is the shipped default *with* the Wave 1 fix.

ADR-0085 forbids reinterpreting its own run; this is a new pre-registration, written in ADR-0086 before any arm runs.

**Rejected alternatives:**
- **Stop a snake_case identifier alone from making a code query `Navigational`.** This changes the analyzer contract (SPEC-0010 class rules) for every code query and moves queries between classes, which G3 cannot hold fixed. The digit fix is local to one channel.
- **Match leading-zero forms (`002` = `2`).** The relevant digit is already present as its own token in both G5 queries. Leading-zero folding would make `002` match `2`, `02`, and `0002` everywhere, a wider change with no case in the sets.
- **Keep every one-character token.** Single letters are articles and conjunctions in pt (`a`, `e`, `o`); they would match most names, collapse IDF, and add work.

## Waves

### Wave 1 — One-character numeric filename terms

- [x] S1.1 ADR-0086 `Proposed`, with the pre-registration of both waves copied from this plan. The SPEC-0006 v0.16 R57 amendment moves to S1.2 (D1). No code.
- [x] S1.2 Tests first, then the change in `collect_scored_terms`, and the SPEC-0006 v0.16 R57 amendment naming the new tests (D1):
  - `filename_scorer_keeps_single_digit_terms_as_whole_tokens`: `helper 2` ranks above newer `helper 7`, `helper 12`, and `helper 20` for `helper 2`; the term matches neither `12` nor `20`;
  - `filename_scorer_still_drops_single_letter_terms`: `a`, `e`, and `o` add no term;
  - the existing R57 tests unchanged;
  - the `FoldedFilenameTable` parity test.
- [x] S1.3 Measure on declared-mtime trees: the shipped default against the default plus the fix (`E1d`), on `sdc-v3` dev, `sdc-smoke-v1` dev, `sdc-context-dev-v1` dev (default) and the three `code_enabled` guard sets.
  - Report `docs/benchmarks/results/<date>-filename-digit-terms/report.md`, with every changed query.
  - Channel-only check of the two G5 queries.
  - Filename channel p95 at 100k files (the ADR-0083 30 ms channel budget).
- [x] S1.4 Adopt or not by the Wave 1 rule. On adoption: the default changes, the engine config hash moves, and the smoke baseline is rebased (`smoke-rebaseline`). Record the outcome in ADR-0086.

**Acceptance:** the new unit tests pass, and the ADR-0083 correctness-fix rule holds on the declared-mtime sets. If the rule fails, stop and do not run Wave 2.

**Tests:** the two named unit tests; the R57 suite; `golden_lexical`; the benchmark report.

### Wave 2 — `Navigational` weight re-run (ADR-0085 protocol, new pre-registration)

- [x] S2.1 Class TSVs from the new E1 indexes; configs for `w ∈ {2, 4, 8, 16, 32}` and `rr512`; `commands.md`.
- [x] S2.2 Determinism control (`e1`, `e1b`); five arms; gates G1–G5; Holm; G6 on the selected arm; `rr512` informational. Report `<date>-navigational-filename-weight-rerun/report.md`.
- [x] S2.3 Adopt the selected arm (it supersedes the `ADR-0054` `Navigational` row; `FusionConfig::default()`, config hash, smoke rebaseline, and SPEC-0010 R42 text) or record "not adopted". ADR-0086 `Accepted` with the outcome.
- [x] S2.4 Close the plan; propose the shared-file edits in the PR description.

**Acceptance:** ADR-0086 records an outcome reached by the pre-registered rule.

**Tests:**
- on adoption: `default_fusion_navigational_row_matches_adr_0086` and the config-hash snapshot test;
- G6 latency on physical T1 goes to the maintainer queue if adopted.

## Affected files and modules

- `crates/seeky-store/src/db.rs` (scorer and tests).
- `crates/seeky-core/src/ranking.rs` (Wave 2, only on adoption).
- `docs/specs/SPEC-0006-*.md`, `SPEC-0010` (R42 text, only on adoption).
- `docs/adr/0086-*.md`.
- `docs/benchmarks/results/<date>-*`.
- The smoke baseline (only on adoption).

**Public contracts:**
- the ranking default and its config hash (persisted measurement files);
- no settings, schema, or Tauri change.

## Risks and rollback

- **More filename noise.** Queries with stray digits (`relatório 2 trimestre`) gain a filename term. IDF keeps common digits cheap; Q2 and every changed query are reported. Rollback: revert S1.2, or ship `Substring`.
- **Latency.** One more exact term per digit costs one more token comparison per name. The 100k channel p95 is measured in S1.3.
- **Wave 2 inherits ADR-0085's small samples (29, 8, 7, 3, 4).** Results stay exploratory, and dev only (ADR-0047).

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should Wave 2 run if Wave 1 is adopted but the G5 queries still lose rank 1 in fusion at `w = 1`? | run; stop | run: G5 decides per arm | S2.2 |

## Decisions

### D1 — The R57 amendment lands with the code (2026-12-08)

- By: claude-opus-5-5
- Options: amend R57 in S1.1 (docs only); amend it in S1.2 with the tests and the code
- Chosen: S1.2. `spec_tests.py --check` requires every test named by an `Implemented` requirement to exist, so naming the new tests before they exist would break the green suite. If S1.4 rejects the fix, reverting S1.2 reverts the amendment with it.
- Revert: n/a

## Log

- 2026-12-08 — claude-opus-5-5 — plan written from ADR-0085's consequences and the G5 mechanism (two queries, `helper 2` / `module 5`, recorded in the diagnosis report §3).
- 2026-12-08 — claude-opus-5-5 — approved by the maintainer; S1.1 done: ADR-0086 `Proposed` (0086 free on `main` and every remote branch), pre-registering Decision 1 (adoption rule D1-Q2, D1-Δ, D1-L; mechanism precondition) and Decision 2 (ADR-0085 protocol on `E1d`). D1 moves the R57 amendment to S1.2.
- 2026-12-08 — claude-opus-5-5 — S1.2 done: `filename_scorer_keeps_single_digit_terms_as_whole_tokens` failed first (newest sibling `helper 12` ranked first), then passed with the `collect_scored_terms` change; `filename_scorer_still_drops_single_letter_terms` and the folded-table parity test (new query `report 3 alpha`) pass; SPEC-0006 v0.16 amends R57.
- 2026-12-08 — claude-opus-5-5 — S1.3 done: report `2026-12-08-filename-digit-terms`. `E1d` equals `E1` in all nine metrics on all six sets (0 differing pairs); D1-Q2 and D1-Δ pass; mechanism check passes (`doc-code-002` and `doc-code-005` rank 1 in the filename channel alone, were 3); D1-L passes (100k p95 10.97 / 10.95 ms vs `E1` 18.81 / 17.93 ms, interleaved on T2).
- 2026-12-08 — claude-opus-5-5 — S1.4 done: Decision 1 adopted by rule and recorded in ADR-0086 (status stays `Proposed` until Decision 2); no default, config-hash, or smoke-baseline change. Wave 1 accepted.
- 2026-12-08 — claude-opus-5-5 — S2.1 done: class TSVs from the six `E1d` indexes, identical to ADR-0085's (29, 7, 8, 3, 4, 0 `Navigational`); configs copied unchanged; `commands.md` (labels `e1d`, `e1db`, `d-nav-w<w>`). Arms started after these were fixed.
- 2026-12-08 — claude-opus-5-5 — S2.2 done: `e1d` = `e1db` on all six sets; all five arms pass G1–G5 (Holm p ≤ 0.0076; the two ADR-0085 G5 queries keep 1.000 / Success@1 at every weight); selection rule → `w = 4` (b = `w32`, `b − w4` CI [−1.54, +10.60]); G6 pass (S2 p95 26.60 vs 26.66 ms, T1-emulated, not budget-eligible); `rr512` +0.30 [−0.08, +0.79]. Report `2026-12-08-navigational-filename-weight-rerun`.
- 2026-12-08 — claude-opus-5-5 — S2.3 done: `default_fusion_navigational_row_matches_adr_0086` failed first, then passed with `FusionConfig::default()` Navigational `filename = 4.0`; `DEFAULT_CONFIG_HASH` → `1bd2f9e4…`; SPEC-0010 v0.9 R42; ADR-0086 `Accepted` with both outcomes.
- 2026-12-08 — claude-opus-5-5 — S2.4 done: full §5 suite green; plan closed; `pr-description.md` carries `smoke-rebaseline: ADR-0086`, the shared-file edits of this plan and of PR #201 (not applied on `main`), and the physical-T1 G6 maintainer-queue item.
