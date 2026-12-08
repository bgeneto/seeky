# Cross-language fusion: stop the lexical channel from burying cross-language hits

- **Status:** done
- **Owner:** claude-opus-5-5
- **Approved:** maintainer (bgeneto), 2026-12-08
- **Updated:** 2026-12-08
- **Branch:** `plan/cross-language-fusion`
- **Records:** ADR-0089 (new, only if a candidate passes); a fusion spec amendment with it if the rule changes specified fusion behavior

## Current state

- **Done, no winner.** `docs/benchmarks/results/2026-12-08-cross-language-gate-study/report.md`:
  - No candidate met the selection rule (D3). The best, C1, gains +13.31 on half A but costs `sdc-v3` 5.64 and `sdc-v1` 3.76 points.
  - The default (ADR-0086) is unchanged and no ADR-0089 is written. Half B of `sdc-xlang-dev-v1` was never read and stays fresh for a later plan.
- **Work in progress:** none.
- **Verify:** `python docs/plans/2026-12-08-cross-language-fusion/gate_study.py --runs <dir> --output <json>` reproduces the report from the eval outputs.

## Context and goal

Evidence (`docs/benchmarks/results/2026-12-08-sdc-xlang-dev-baseline/report.md`, 156 city-anchored cross-language queries on `sdc-s`):

| | Lexical | Dense | Fused (ADR-0086 default) |
|---|---:|---:|---:|
| nDCG@10 | 0.00 | 40.32 | 21.38 |

- **The loss:** fused − dense is −18.94 points (95 % CI −21.76 to −16.34). It holds in both directions (pt→en −20.6, en→pt −17.3) and both halves.
- **Mechanism:** the lexical channel returns only documents in the query's language, which never answer a cross-language query. Class-weighted RRF ranks them above dense's correct hits.
- **Already rejected:** a global cut of the lexical weight for `Conceptual` queries (ADR-0083) costs monolingual queries more than it gains.
- **Gates tried so far:** two per-query gates flag 69/156 and 89/156 cross-language queries. On the monolingual sets the better one also flagged 31/222.

**Goal:** a per-query rule that recovers most of the cross-language loss without a measurable monolingual regression. It ships as the default only if it passes the gates below, through ADR-0089. If no candidate passes, the plan closes with a report and the default unchanged.

## Scope and non-scope

- **In scope:**
  - query-time signals already available on CPU: the query's language from the existing heuristic identifier, the languages of the candidate documents, and the agreement between lexical and dense rankings;
  - a fusion adjustment for queries the rule flags;
  - the ADR, the bake-off report, and the default change.
- **Not in scope:**
  - query translation or any generative model (P6, ADR-0021);
  - a new model or dependency;
  - a multilingual lexical analyzer (a separate plan if this one shows the need);
  - UI changes.

## Approach and rejected alternatives

**Candidates.** All are computed from what the search already has, and each is small enough to cost no measurable latency (P4):

| Id | Flag the query when | Then |
|---|---|---|
| C1 | dense top-10's dominant document language ≠ the query's language | lexical weight 0 for this query |
| C2 | as C1 | lexical keeps only hits whose language matches dense's dominant language |
| C3 | the query's language ≠ the dominant language of dense top-10, **and** lexical and dense top-10 share no document | lexical weight 0 |
| C4 | no gate: in every query, a lexical hit in a language that has no document in dense top-10 loses its lexical contribution | — |

- **Why these:** C2 and C4 act on documents, not whole queries. A mixed-language library keeps its same-language lexical hits, and only the wrong-language ones lose ground.
- **The offline study:** all four are simulated first from saved `run.trec` files plus document languages (Wave 1). The engine changes only for the winner.

**Selection rule.** On half A of `sdc-xlang-dev-v1`, a candidate must:
- gain at least 10 nDCG@10 points over fused, with the CI excluding 0;
- move no monolingual dev set by more than −1.0 point nDCG@10, with the CI including 0: `sdc-v3` dev, `sdc-v1` dev, `sdc-smoke-v1`, `sdc-context-dev-v1`.

The best candidate that passes is confirmed once on half B, with the same thresholds. A miss on half B ends the plan, with no retuning on B.

**Rejected:**
- **Lower the lexical weight for all queries:** ADR-0083 already measured the monolingual cost.
- **Dense-only results for every query:** loses the lexical gains on exact terms, identifiers, and filenames (ADR-0054, ADR-0086).
- **Translating the query:** a generative model; P6 forbids it.

## Waves

### Wave 1 — Offline gate study (no engine change)

- [x] S1.1 Collect the inputs:
  - lexical, dense, and fused `run.trec` for half A and for each monolingual dev set, at the ADR-0086 config;
  - each document's language from the corpus manifests;
  - the query language from the same heuristic identifier the engine uses (`seeky-extract` `HeuristicLanguageIdentifier`), called through a small `seeky-bench` subcommand or a test-only binary. Decide which in D1.
- [x] S1.2 Simulate C1–C4 by re-fusing the saved rankings (same k=60 and class weights), score them with `seeky-eval`'s metrics, and apply the selection rule on half A and the monolingual sets.
- [x] S1.3 Write the study report at `docs/benchmarks/results/<date>-cross-language-gate-study/report.md`, naming the winner or stating that none passes.

**Acceptance:**
- every candidate is reported with the CIs on half A and on each monolingual set;
- the winner, if any, meets the selection rule.

**Tests:**
- the simulation's re-fusion of the unmodified rankings reproduces the engine's fused nDCG@10 exactly on half A (a characterization check);
- unit tests for the language-dominance and overlap functions.

### Wave 2 — Engine change behind a config switch (only if Wave 1 has a winner)

- [-] S2.1 ADR-0089 (draft): the rule, its thresholds, the evidence, and the off switch. It goes to review.
- [-] S2.2 Implement the winner in `seeky-search` behind a fusion config field, off by default.
  - It uses the document language stored at indexing.
  - No new lock or I/O on the query path; no per-hit allocation in the fusion loop.
- [-] S2.3 A microbenchmark of the fusion step with the switch on and off.

**Acceptance:**
- with the switch off, every existing golden and fusion test is unchanged;
- with it on, the engine matches the Wave 1 simulation on half A within 0.5 points;
- the fusion step costs ≤ 5 % more in the microbenchmark.

**Tests:**
- property tests in `fuse.rs`:
  - a query whose dense and lexical languages agree is fused exactly as before;
  - a flagged query never ranks a lexical-only hit above the same dense hit it ranked below before;
- examples for pt→en, en→pt, and a mixed-language library;
- the microbenchmark next to `fuse.rs`.

### Wave 3 — Confirm and adopt

- [-] S3.1 Confirm on half B and re-run the monolingual sets with the engine build, switch on. The report goes to `docs/benchmarks/results/<date>-cross-language-fusion-confirm/report.md`.
- [-] S3.2 If confirmed: ADR-0089 accepted, the switch on by default, and a CHANGELOG line proposed in the PR. If not: ADR-0089 rejected and the switch stays off. Record the decision in the plan.
- [x] S3.3 Close the plan.

**Acceptance:**
- the half-B gain meets the selection rule, and no monolingual set regresses beyond it;
- the search latency budget holds.

**Tests:** the §5 green suite. The gates use `seeky-bench` eval and perf.

## Affected files and modules

- `crates/seeky-search/src/fuse.rs`, `config.rs`, and maybe `pipeline.rs` (Wave 2).
- `tools/seeky-bench` (Wave 1: a query-language helper, if D1 picks it).
- `docs/adr/0089-*.md` and the ADR index (the index goes in the PR description).
- `docs/benchmarks/results/` (two reports).
- **Public contracts:** the fusion config gains one field (an old settings file still loads, and the field defaults to off until S3.2). The `Engine` API and Tauri commands are unchanged.

## Risks and rollback

| Risk | Shows as | Rollback |
|---|---|---|
| The query-language identifier is unreliable on short queries | Monolingual queries flagged; regressions in S1.2 | Prefer C2/C4, which act on documents and need no query language |
| A mixed-language library loses useful same-language lexical hits | Regression on `sdc-context-dev-v1` or `sdc-v3` mixed queries | The selection rule rejects the candidate |
| The SDC anchoring flatters the gain | Large gain on `sdc-xlang-dev-v1`, nothing elsewhere | The report says so; the default stays off until a second set agrees |
| Wave 2 changes ranking for unflagged queries | Golden tests move | The switch is off by default; revert the S2.2 commit |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Query-language identifier for the study | `seeky-bench` subcommand; test-only binary | Settled by D1: the declared language (upper bound); no subcommand | — |

## Decisions

### D3 — No candidate passes; close after Wave 1 (2026-12-08)

- By: claude-opus-5-5, applying the approved selection rule.
- C1 and C1L gain +13.31 on half A (CI 9.53 to 17.43), but cost `sdc-v3` −5.64 and `sdc-v1` −3.76, both CIs below 0. C3, C2, and C4 fail too.
- The one stricter variant, C5, gains +9.66 (below 10) and still costs `sdc-v1` −2.30 (CI −4.16 to −0.66).
- Waves 2–3 are dropped: no engine change, no ADR. A query-term language signal is named as a follow-up in the report, not started.

### D2 — At most one stricter gate after the first scoring (2026-12-08)

- By: claude-opus-5-5.
- After C1–C4 failed on the monolingual sets, one variant (C5) was fixed in the script before it was scored, and no other. This keeps the selection from becoming a search over gates on the dev sets.

### D1 — Exact candidates through a `nolex` engine run; declared query language (2026-12-08)

- By: claude-opus-5-5.
- `seeky-bench` saves no per-channel ranking, so a re-fusion of the saved runs cannot reproduce the fused ranking: the filename channel is missing. The query-level candidates therefore choose per query between two real engine runs, `fused` and `nolex` (lexical weight 0, on its own index, since the index records the config hash). The document-level candidates C2 and C4 are approximations over the fused run.
- The study uses the query file's declared language, an upper bound for any identifier, instead of a new `seeky-bench` subcommand. C1L, which needs no identifier, scores the same as C1. This settles open question 1.

## Log

- 2026-12-08 — claude-opus-5-5 — plan written (draft), after the `sdc-xlang-dev-v1` baseline.
- 2026-12-08 — claude-opus-5-5 — approved by the maintainer; in progress.
- 2026-12-08 — claude-opus-5-5 — S1.1/S1.2: lexical, dense, fused, and `nolex` runs on half A of `sdc-xlang-dev-v1` and on `sdc-v3`, `sdc-v1`, `sdc-smoke-v1`, and `sdc-context-dev-v1` (dev); `gate_study.py` reproduces `seeky-eval` exactly. C1 +13.31 on half A, but −5.64 on `sdc-v3` and −3.76 on `sdc-v1`; the one stricter variant C5 fails too (D2, D3).
- 2026-12-08 — claude-opus-5-5 — S1.3/S3.3: gate-study report; no candidate passes; Waves 2–3 dropped; plan done with the default unchanged.
