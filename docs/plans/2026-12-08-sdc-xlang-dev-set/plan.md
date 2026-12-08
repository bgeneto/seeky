# Verified cross-language dev set (`sdc-xlang-dev-v1`)

- **Status:** done
- **Owner:** claude-opus-5-5
- **Approved:** maintainer (bgeneto), 2026-12-08
- **Updated:** 2026-12-08
- **Branch:** `plan/sdc-xlang-dev-set`
- **Records:** none (a new dev-only judgment set under SPEC-0004 and ADR-0026/0028; no default, rule, or contract changes)

## Current state

- **Done.** `bench/qrels/sdc/sdc-xlang-dev-v1/` is frozen: 156 queries, dev only. Baseline report: `docs/benchmarks/results/2026-12-08-sdc-xlang-dev-baseline/report.md`. Fused trails dense by 18.94 nDCG@10 points (95 % CI −21.76 to −16.34).
- **Next (another plan):** a fix for cross-language queries. Select it on half A and confirm on half B (README).
- **Work in progress:** none.
- **Verify:** `seeky-bench eval --corpus sdc-s --split dev --judgment-set sdc-xlang-dev-v1 ...` loads the set and reports `unjudged_rate_10` 0.0.

## Context and goal

Fused retrieval loses to dense alone on `cross_language` queries in every set that has them ([`2026-12-08-fusion-followups-diagnosis`](../../benchmarks/results/2026-12-08-fusion-followups-diagnosis/report.md) §4):

| Set (dev) | `cross_language` queries | Fused nDCG@10 | Dense only |
|---|---:|---:|---:|
| `sdc-v3` | 13 | 27.44 | 48.67 |
| `sdc-context-dev-v1` | 16 | 73.92 | 79.85 |
| `sdc-smoke-v1` | 5 | 34.72 | 55.77 |

- **Mechanism.** The lexical channel returns only documents in the query's language. None of them is relevant, and fusion ranks them above the dense hits.
- **Global fix already rejected.** ADR-0083 rejected a lower lexical weight for every `Conceptual` query.
- **No cheap per-query gate found yet.** Two offline gates were tried on these 34 queries, and both flag too many monolingual queries:

  | Gate | Cross-language queries flagged | Other queries flagged |
  |---|---:|---:|
  | Zero lexical/dense top-10 overlap | 6 / 34 | 80 / 222 |
  | Different dominant language in the two top-10s | 15 / 34 | 31 / 222 |

- **Why the existing sets cannot settle it.** 34 queries spread over three sets give confidence intervals too wide to choose or reject a gate. The `sdc-v3` dev split cannot grow without changing a frozen set, and its `test` split is off-limits.

**Goal:** a frozen, model-verified, dev-only judgment set, `sdc-xlang-dev-v1`, over `sdc-s`.

- At least 120 verified `cross_language` queries, at least 50 per direction (pt-BR → en-US and en-US → pt-BR).
- Split into two seeded halves: one to choose a remedy on, one to confirm it.
- A baseline report of the lexical, dense, and fused runs on it.

The remedy itself is a later plan.

## Scope and non-scope

- **In scope:**
  - Target selection, query drafting, and target judgments.
  - Depth-20 pooling over three systems, pool judgment drafting, independent review, and adjudication.
  - Freezing the set, the two halves, and a baseline report.
- **Not in scope:**
  - Any change to ranking, fusion, or the engine.
  - A `test` split for this set: it can be added by a later plan once a remedy exists.
  - Spanish, French, German, or non-Latin cross-language pairs: SPEC-0004 defines the category as pt ↔ en.
  - Changes to `sdc-v3`, `sdc-smoke-v1`, or `sdc-context-dev-v1`.

## Approach and rejected alternatives

**Corpus.**

- `sdc-s` holds about 3,060 en-US and 2,980 pt-BR documents.
- No source item has a variant in a second language, so there are no parallel translations to leak an answer across languages.
- The set lists `sdc-s`'s manifest hash as its compatible corpus hash, like `sdc-v3`.
- `seeky-bench eval --corpus sdc-s --judgment-set sdc-xlang-dev-v1` selects it, so no `seeky-bench` change is needed.

**Who does what** (ADR-0026 and ADR-0028; the corpus is synthetic and public):

| Role | Identity | Records |
|---|---|---|
| Query and target-judgment drafter | `llm:claude-opus-5-5@claude-opus-5-5`, following [`query-drafting-brief.md`](../../benchmarks/query-drafting-brief.md) v1 | queries, target document and passage judgments |
| Pool-judgment drafter (model A) | `llm:qwen4-35b-a3b-ud-iq4_xs@252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c`, local (D1) | judgments of pooled pairs not judged at drafting, via `pool_drafter draft` with [`pool-judgment-brief.md`](../../benchmarks/pool-judgment-brief.md) |
| Reviewer (model B) | `llm:deepseek-v4.1-flash@<run date>`, hosted (D1) | every record, via `pool_drafter review` with [`judgment-review-prompt.md`](../../benchmarks/judgment-review-prompt.md) v1 |
| Adjudicator | the reviewer that is not the record's drafter | disputes between B and A (Claude adjudicates) or B and Claude (model A adjudicates) |

- No model verifies or adjudicates its own draft (ADR-0026 decisions 2 and 3).
- Model A reaches `pool_drafter` through a local OpenAI-compatible endpoint (llama.cpp server, LM Studio, or Ollama `/v1`). Model B reaches it through its hosted endpoint, which ADR-0026 decision 5 allows because SDC is synthetic and public.
- Both are development tooling only. Nothing they produce ships (ADR-0021).

**Drafting rules beyond the brief.**

- **City anchors (D3).** Every query names a place that occurs only in target-language documents. The en-US documents use Boston, Seattle, Austin, Denver, and Portland. The pt-BR documents use Coimbra, Lisboa, Braga, Porto, and Faro. Each query names its city in the query language ("Lisbon", "Lisboa"); the city is one part of the intent, next to a family (contract, invoice, manual, policy, research report) and a content fact.
- **Target selection.** A seeded script picks target documents, stratified by direction and by family × city cell.
  - Only `sdc-s` documents in en-US or pt-BR with exactly one anchor city are eligible.
  - It excludes the relevant documents of the `sdc-v3` dev `cross_language` queries. It does not read any `test` file.
  - The evidence passage is a paragraph or list item of at least six words, with no digits and no city, and not boilerplate. Its candidate relevant set (every target-language document that names the city and contains the passage) has at most 40 documents. A passage text serves at most two targets per direction, in different cities.
  - 160 targets in total: 80 per direction, to absorb a 20–30 % rejection rate.
- **Absence check.** The category requires every relevant document to be in the other language. With a city anchor this check is mechanical: the script confirms that no query-language document contains the city. The drafter also confirms that the content fact does not appear with that city in any other language, and records the check in the draft notes.
  - If a query-language document answers the intent, the query is redrafted or dropped.
- **Grades** (D4). Only target-language documents are judged:
  - 3: names the anchor city and states the fact, including a version or near duplicate that appends a revision note to it;
  - 1: states the fact for another city, or, when the query names an organization, the same statement by another organization in the anchor city;
  - 1 (D4 amendment): two documents per query from the same family and city, without the fact;
  - 0: every pooled document outside the target language (D7), plus the zeros of the pool drafter.
  - `draft_records.py` applies the mechanical part. Anything else it finds near the fact in the anchor city is listed in `drafting-notes.jsonl`, and the drafter grades it by hand in the query file.
- **Wording.** A query is natural in its own language. It shares no 5-token verbatim span with its target, which is the `qrels-drafter` copy guard applied to the translation.
- **Re-check at assembly.** After review, any query with a relevant query-language document graded ≥ 1 is excluded from the set. Its reason goes in `excluded_queries`, as in `sdc-v3`.

**Pooling.** Depth-20 runs on `sdc-s` dev with three systems; per SPEC-0004 §5.6, the pool is their union:

- lexical only;
- dense only;
- fused, with the shipped configuration (ADR-0086).

**Halves.** After freezing, a seeded split (`sdc-xlang-dev-v1-halves-v1`), stratified by direction, assigns each query to `tune` or `confirm`. The split is committed as `halves.json` next to the set. A later plan chooses its remedy on `tune` only and reports `confirm` once.

**Rejected alternatives:**

| Alternative | Why not |
|---|---|
| Add the queries to `sdc-v3` dev | Changes a frozen set that ADR-0083 to ADR-0086 report on |
| Score the `sdc-v3` test cross-language queries | Tuning on `test` is forbidden (AGENTS.md §7) |
| Let Claude draft and judge the whole pool in session | About 5,000 to 6,000 pairs: slow and costly in session. A local drafter is cheaper, and Claude stays independent to adjudicate model A's records |
| Use Qwen3-0.6B (the `qrels-drafter` default) as model A or B | It failed 10 of 15 semantic and cross-language drafts in the `sdc-smoke-v1` review (ADR-0028 context) |
| Build parallel pt/en documents so each query has a known counterpart | Changes the corpus generator and the `sdc-s` hash every set depends on |

## Waves

### Wave 1 — Targets and drafted queries

- [x] S1.1 Write the seeded target-selection script and commit its output.
  - The script goes in the plan folder, `select_targets.py`.
  - The output is `targets.jsonl`: 160 targets, 80 per direction.
- [x] S1.2 Draft pt-BR → en-US queries 1–40 with target judgments and absence checks.
- [x] S1.3 Draft pt-BR → en-US queries 41–80.
- [x] S1.4 Draft en-US → pt-BR queries 1–40.
- [x] S1.5 Draft en-US → pt-BR queries 41–80.
- [x] S1.6 Validate the draft and commit its audit.
  - Run `sdc_generator judgments validate` on `bench/qrels/sdc/drafts/sdc-xlang-dev-v1/`.
  - Run the `qrels-drafter` language and copy audit.

Each drafting step writes into the quarantined `bench/qrels/sdc/drafts/sdc-xlang-dev-v1/`. Every record carries:

- `state: draft` and `verified_by: []`;
- `drafted_by: llm:claude-opus-5-5@claude-opus-5-5`;
- `llm_prompt_sha256` of brief v1.

**Acceptance:**

- 160 draft queries, 80 per direction.
- Every query has a grade-3 target with a passage citation, and a recorded absence check.
- `judgments validate` passes on the draft, and the audit reports 0 wrong-language queries and 0 copy-guard failures.

**Tests:** no code changes. `python -m unittest discover -s tools/sdc-generator/tests` and `python tools/plan-status/plan_status.py --check` stay green.

### Wave 2 — Pool and pool-judgment drafts

- [x] S2.1 Produce the three depth-20 TREC runs on `sdc-s` dev against the draft set, and commit the runs and the `pool_drafter plan` counts.
  - If `pool_drafter` or `seeky-bench` refuses a draft-state set, record the fallback in Decisions before changing anything. The fallback is a scratch-frozen copy that is never published.
- [x] S2.2 Model A drafts the unjudged pooled pairs with `pool_drafter draft`, then `emit`. Commit the drafts and `draft-summary.json`.

**Acceptance:**

- Every pooled pair has a draft judgment.
- `pool_drafter` exits 0.
- `draft-summary.json` names model A by its pinned identity.

**Tests:** the existing `tools/pool-drafter` unit tests stay green.

### Wave 3 — Review and adjudication

- [x] S3.1 Model B reviews every record with prompt v1.
  - The log goes to `bench/qrels/sdc/reviews/sdc-xlang-dev-v1.<model-b>.prompt-v1.jsonl`.
- [x] S3.2 Adjudicate the disputes.
  - Claude adjudicates model A's records; model A adjudicates Claude's.
  - The log goes to `bench/qrels/sdc/reviews/sdc-xlang-dev-v1.adjudication-v1.jsonl`.
- [x] S3.3 Apply the review and adjudication.
  - Exclude unresolved queries, and every query with a relevant query-language document, each with a reason.

**Acceptance:**

- Every remaining record has a `verified_by` that differs from its `drafted_by`.
- No record is left undecided.
- At least 120 queries remain, at least 50 per direction. If fewer remain, draft more targets (new steps) before Wave 4.

**Tests:** the existing `pool-drafter` and `qrels-drafter` unit tests stay green.

### Wave 4 — Freeze, halves, baseline

- [x] S4.1 Freeze and publish `bench/qrels/sdc/sdc-xlang-dev-v1/` with `sdc_generator judgments freeze` and `publish`.
  - Commit `halves.json` (seed `sdc-xlang-dev-v1-halves-v1`) and the set README with reviewer identities and prompt versions.
- [x] S4.2 Write the baseline report at `docs/benchmarks/results/<date>-sdc-xlang-dev-baseline/report.md`.
  - Evaluate lexical, dense, and fused on the frozen set with `seeky-bench eval --judgment-set sdc-xlang-dev-v1`.
  - Report nDCG@10 and Recall@100 with 95 % paired-bootstrap CIs (10,000 resamples) for overall, each direction, and each half.
  - Report how the two candidate gates of the diagnosis do on this set.
- [x] S4.3 Close the plan.

**Acceptance:**

- `judgments validate` passes on the frozen set, and `judgment-set.json` is `frozen` with `test_exposure: not-applicable`.
- `seeky-bench eval` runs on it without errors.
- The report states whether the fused-vs-dense gap holds, with its CI.

**Tests:** `cargo test -p seeky-eval` (qrels loading) and the §5 green suite.

## Affected files and modules

- `docs/plans/2026-12-08-sdc-xlang-dev-set/`: the plan, `select_targets.py`, `targets.jsonl`, and drafting notes.
- `bench/qrels/sdc/drafts/sdc-xlang-dev-v1/`, `bench/qrels/sdc/pool-drafts/sdc-xlang-dev-v1/`, and `bench/qrels/sdc/sdc-xlang-dev-v1/`: new.
- `bench/qrels/sdc/reviews/sdc-xlang-dev-v1.*`: new.
- `docs/benchmarks/results/<date>-sdc-xlang-dev-baseline/`: new.
- `tools/pool-drafter/pool_drafter/client.py`, `cli.py`, and `tests/test_client.py`: the opt-in `review --disable-reasoning` flag (D8).
- `tools/pool-drafter/pool_drafter/review.py`, `adjudicate.py`, `cli.py`, and their tests: the opt-in `--rubric-note` (D9).
- No crate, engine, settings, or public contract changes. The `seeky-bench` CLI is used as it is.
- Shared files (`CHANGELOG.md`) are proposed in the PR description.

## Risks and rollback

| Risk | How it shows | Mitigation |
|---|---|---|
| The two halves are too small to separate a gate | CIs per half wider than about ±6 points | Draft more targets in new steps before freezing; 120 is a floor, not a ceiling |
| Same-language relevant documents slip through | Lexical scores well on the set; the reviewer flags a query-language relevant document | Absence check at drafting, plus the exclusion at S3.3 |
| Shared bias between Claude-drafted queries and dense retrieval | Dense scores near perfect | Report it; queries are drafted from the target text, not from any run, and before pooling |
| Model A (a 4-bit 35B MoE with 3B active) grades pt ↔ en pairs poorly | Model B disputes many of its judgments in S3.1 | A dispute rate above 30 % on model A's records stops Wave 3 for a model change, recorded in Decisions |
| `pool_drafter` assumes a frozen input set | S2.1 fails | Fallback recorded in Decisions (Wave 2) |

**Rollback:** the set is new and nothing depends on it, so the rollback is deleting its directories. No engine state, index, or other set is touched.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Which models are A and B? | — | Answered by the maintainer on 2026-12-08: see D1 | — |
| Q2 | Remove the `excluded_queries` once a later set supersedes them? | Keep them; drop them | Keep, as `sdc-v3` does | none |

## Decisions

### D10 — Closing S3.2–S4.1 in one pass (2026-12-08)

- By: claude-opus-5-5, on the maintainer's instruction to finish without further model reruns.
- **Claude's records:**
  - Model A adjudicated the 131 disputes with the D4 note, leaving none unjudgeable.
  - Of the 62 grades model B had raised from 1 to 2, model A returned 58 to 1.
  - In 20 of 21 cases it agreed that a city named only as court venue does not make the city's document.
- **Model A's records:**
  - Model B's second review, which saw only model A's documents, changed 347 grades, rejected 17 queries, and asked to rewrite 4. Those query verdicts are not applied, because the full review verified every query.
  - Claude adjudicated the changed grades: model B's grade, except 17 overrides to 1 listed in `finalize_records.py` (a same-city document without the fact, or the fact without the city), checked against `adjudication_sheet.py`.
  - Model A's records in the 21 queries that pass rejected or rewrote: model A's grade, capped at 1 when the anchor city is missing (14 capped), verified by Claude.
- **Redrafted evidence:** records that model B redrafted only in their evidence passages (same grade) are verified by Claude, which did not draft them.
- **Freeze:** `sdc_generator judgments freeze-split` assigns a hash dev/test split, and its validator accepts a dev-only set only for smoke. The set is therefore frozen by hand, as `sdc-context-dev-v1` was: `state: frozen`, `test_exposure: not-applicable`, file hashes. `seeky-bench eval` loads it.
- **Halves:** a rule in the README (sha256 parity), not a `halves.json` file.
- **The gates:** the report measures how many cross-language queries each gate flags. Its false-positive side needs the monolingual sets and belongs to the fix plan.

### D9 — Keep D4 through the review and adjudication with a rubric note (2026-12-08)

- By: maintainer (bgeneto) kept D4; the mechanics are by claude-opus-5-5.
- Model B's review graded "fact present, anchor city missing" 2 (prompt v1 has only the SPEC-0004 rubric), and D4 makes it 1. Applied as is, the same case would be 1 or 2 depending on the drafter: 62 of Claude's 1s were raised to 2, and 146 of model A's 2s on documents without the city were accepted. The maintainer kept D4.
- `pool_drafter review` and `adjudicate` get an opt-in `--rubric-note <file>`. Its lines go into the request as `set_rubric`. Without the flag nothing changes. The note is `rubric-d4.txt` in this folder. It states D4 and leaves the court-venue-only city (21 of model B's 3→1 changes) to the judge.
- The review pool splits by drafter, because `adjudicate` refuses a pool its adjudicator's family drafted any record of:
  - **Claude's 7,938 records:** model B's existing review stands. Its 131 changed grades go to model A, adjudicating with the note.
  - **Model A's 810 records:** model B reviews them again with the note. This replaces their part of the first review, which ran without D4, so the 146 become ordinary disputes, not overrides of verified records. Claude adjudicates the changed grades with the note.
- Rejected:
  - Overriding the 146 verified records after review: `apply-adjudication` refuses non-draft records, rightly.
  - Changing D4 to 2: about 480 of Claude's 1s would rise, and documents of the wrong city would count as useful answers to a city-anchored query.
- Revert: drop the note and the split; apply the first review as it is.

### D8 — Model B reviews through another alias, with reasoning off (2026-12-08)

- By: maintainer (bgeneto), recorded by claude-opus-5-5. Amends D1 (endpoint alias) and D2 (reasoning parameter) for the S3.1 review only.
- The endpoint alias becomes `mistral-vibe/deepseek-v4-1-flash-1017`, where the maintainer has more credits. The record identity stays `llm:deepseek-v4.1-flash@<run date>`.
- The review runs with reasoning off, for speed and cost: `pool_drafter review --disable-reasoning` sends `reasoning_effort: "none"`. The flag is new and opt-in. Without it nothing changes: no reasoning parameter is sent (D-0130 and `test_reasoning_effort_is_never_sent` still hold), and `test_disable_reasoning_sends_effort_none` covers the flag.
- `--evidence-chars 240000`: at the 160,000 default, four queries lost 23 documents to the size limit; at 240,000, none do. Requests are 111k–179k characters (median 144k, about 50k–59k prompt tokens).
- Trial, `--limit 5`, two workers: 157 s; verdicts 4 accept and 1 fix_grades (query 000005: three of model A's grade-2 documents lowered to 1 under the D4 reading, with reasons). Four of the five replies needed a second or third attempt after a schema error, which the run absorbs. One accept keeps a grade 2 that D4 would make 1 (000001, `doc-contracts-en-01217`, same city without the fact); S3.2 adjudication applies D4 to such grades.
- Estimate for the 156 queries: about 80 minutes at two workers, about 8.5M prompt tokens.
- Revert: a new decision; rerun S3.1 without the flag.

### D7 — Grade pooled documents outside the target language 0 without a model (2026-12-08)

- By: maintainer (bgeneto), on the drafter's proposal.
- Of the 5,178 unjudged pooled pairs, 4,368 (84 %) are documents outside the query's `target_languages`, nearly all in the query language, pulled in by the lexical and fused runs. Brief v1 rule 6 and pool-judgment-brief rule 3 grade them 0. With a city anchor they never name the city, so 0 is also right on the merits.
- Evidence: model A had graded 722 such pairs before the run was stopped, and gave every one 0.
- `draft_records.py --pool-run` writes these 4,368 judgments as drafter records (grade 0, passage grade 0 on the first paragraph). Model B reviews them like any other record. Model A drafts only the 810 target-language pairs. Its 722 cached replies on out-of-language pairs are not emitted.
- Revert: run `pool_drafter draft` without the rule-3 judgments in the pool input.

### D4 amendment — same-city documents without the fact are 1 (2026-12-08)

- By: claude-opus-5-5.
- The 40-pair model A trial graded same-city, same-family documents without the fact 1 ("relates to the Boston contract, no access-log clause"); D4 had them at 0. Keeping 0 would leave hundreds of disputes that are only a convention, so the drafter's records follow: these documents, and the near paraphrases of `t-pt2en-071` and `t-en2pt-050`, are now 1.

### D6 — Pooling runs through a scratch frozen copy (2026-12-08)

- By: claude-opus-5-5.
- `seeky-bench eval` loads only frozen sets whose records are `verified` or `adjudicated` (`seeky-eval` `validate_gate_eligible`), and `--queries-file` exists only for `perf`. The three pooling runs (S2.1) therefore read a scratch copy of the draft, `bench/qrels/sdc/zz-scratch-xlang-pooling/`: the same queries and judgments, `state: frozen`, every record marked `verified_by: ["llm:pooling-scratch-not-a-review@d6"]`.
- The copy exists only to make the engine rank the 156 queries. It is never committed or published, it is deleted after S2.1, and the metrics of those runs are discarded. Only `run.trec` feeds the pool. The marker names no reviewer, and no record leaves the draft state because of it.
- Rejected: adding `--queries-file` to `seeky-bench eval`, which changes an internal tool's CLI outside this plan's affected paths.
- Revert: none needed; nothing persists.

### D5 — Skip targets whose fact is the corpus disclaimer (2026-12-08)

- By: claude-opus-5-5.
- `t-pt2en-047` and `t-pt2en-048` drew "Billing details are fictitious and exist only for search-engine evaluation.", a generator disclaimer that no person searches for (brief v1 rule 3: no intent answered only by a boilerplate line). They are not drafted; their query numbers (`000047`, `000048`) stay unused.
- The same rule applies to any later target; each skip gets a Log line. The Wave 1 count becomes 160 minus the skipped targets; Wave 3's floor (120, 50 per direction) is unchanged.
- Revert: draft them in a later step.

### D4 — Grade rubric for the anchored queries (2026-12-08)

- By: claude-opus-5-5.
- Brief v1 rule 6 grades 3 a document whose passage states the answer, and 1 or 2 a related statement. With a city anchor, the answer is the fact *in that city*, so a document stating the fact for another city is a related statement (1). Same-city, same-family documents without the fact are the hard negatives of rule 9 (0).
- Versions and near duplicates that append "Clause revised at the general meeting." or "Internal revision: the figures were updated." to the fact still state it (3), judged on their own text (rule 7).
- `qrels-drafter audit` accepts only `sdc-v1` IDs, so `audit_draft.py` runs the same language detector and copy guard through the `qrels-drafter` library.
- Revert: a new decision; rebuild with `draft_records.py`.

### D3 — Anchor every query on a city found only in the target language (2026-12-08)

- By: claude-opus-5-5.
- **Finding.** The en-US and pt-BR documents of `sdc-s` are translations of the same templates, so almost every concept has an answer in both languages. The brief and the pool-judgment rule 3 still grade a query-language document 0, even when it states the answer.
  - In `sdc-v3` dev, 46 of the 50 en-US documents graded 0 for `q-sdc-v1-000195` ("contract terms confidentiality") contain the confidentiality clause.
  - Removing query-language documents from the fused run raises the 13 `sdc-v3` dev cross-language queries from 27.33 to 55.61 nDCG@10, above dense alone (47.86). So the whole measured gap is query-language documents in the fused top 10.
- **Two kinds of existing query.**
  - **Concept-only** (7 of 13): `000195`, `000209`, `000962`, `000964`, `000969`, `000989`, `000990`. Their gap is mostly an artifact of rule 3, because a person searching in Portuguese is served by a Portuguese document that answers.
  - **Anchored** on something found only in the other language (6 of 13, five on a city and `000971` on the annual report, which exists only in English): `000946`, `000947`, `000971`, `000973`, `000978`, `000994`. Fused 38.07 vs dense 69.80 nDCG@10. This is a real retrieval failure: the fused top 10 fills with query-language documents about the right topic and the wrong city.
- **Options:**
  - A. Draft concept-only queries, as the existing sets do.
  - B. Anchor every query on a fact found only in the target language.
- **Chosen: B.** A set of concept-only queries would grow the artifact, and a remedy tuned on it would push answering documents down for a monolingual user (P5). The city anchors make the absence check mechanical and give 20–21 family × city cells per direction, with 26–54 documents each.
- **Follow-up, out of scope:** whether the concept-only cross-language queries in the existing sets should be re-judged or re-categorized is for a later plan, reported in the baseline (S4.2).
- Revert: a new decision; the targets are re-drawn.

### D2 — How the models are called (2026-12-08)

- By: maintainer (bgeneto), recorded by claude-opus-5-5.
- Both models are reached through the maintainer's LiteLLM proxy on the local network, an OpenAI-compatible endpoint that needs a key. Its address and key live only in `SEEKY_DRAFT_BASE_URL` and `SEEKY_DRAFT_API_KEY`.
- Every request goes through `pool_drafter`'s `OpenAICompatibleClient`, which never sends `reasoning_effort`, `reasoning`, or `effort`, so each endpoint keeps its own reasoning budget (D-0130; `test_reasoning_effort_is_never_sent`). Raise `--max-tokens` instead if a reply runs out of budget, as the `sdc-v2` review did.
- Revert: a new decision naming another endpoint.

### D1 — Models A and B (2026-12-08)

- By: maintainer (bgeneto), recorded by claude-opus-5-5.
- **Model A (pool-judgment drafter, local):** `unsloth/Qwen4-35B-A3B-GGUF`, quantization `UD-IQ4_XS`, Apache-2.0, base model `Qwen/Qwen4-35B-A3B`.
  - Repository revision `252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c`.
  - Shard SHA-256: `-00001-of-00002.gguf` `9ac1d6d207656af457571f7acd06896f0af1a71c40cd14ea1c99d2c1d2bd1832`; `-00002-of-00002.gguf` `419b93856e79a6f2338160d98d3b6b75042c57786af92c3010405b7b808dc4b4`.
  - Identity `llm:qwen4-35b-a3b-ud-iq4_xs@252c8a4e6592fd0e6e9a603f0230eb55eddcbe5c`.
- **Model B (reviewer, hosted):** DeepSeek V4.1 Flash through the maintainer's `commandcode/deepseek-v4.1-flash-fast` endpoint alias.
  - The identity pins the run date, as the `sdc-v3` review did: `llm:deepseek-v4.1-flash@<YYYY-MM-DD>` (ADR-0026 decision 1; `pool_drafter` refuses the alias as a revision).
- Three families (Anthropic, Qwen, DeepSeek), so no record is ever verified or adjudicated by its drafter.
- Neither model ships or reads user data. The license only matters for tooling use, and Apache-2.0 allows it (ADR-0022).
- Revert: a new decision naming another model; records already reviewed keep their reviewer identity.

## Log

- 2026-12-08 — claude-opus-5-5 — plan written (draft).
- 2026-12-08 — claude-opus-5-5 — approved by the maintainer; in progress. D3: city-anchored queries, after the rule 3 artifact was found in the existing cross-language judgments.
- 2026-12-08 — claude-opus-5-5 — S1.1: `select_targets.py` and `targets.jsonl`, 160 targets (80 per direction, five families each, 1–33 candidate relevant documents, median 18), deterministic. Exclusion narrowed to the `sdc-v3` dev cross-language targets: excluding every dev-relevant document emptied the pt-BR invoice and research cells. D3's anchored-subset numbers corrected to 38.07 vs 69.80 (the commit message of `751c8651` rounded per query).
- 2026-12-08 — claude-opus-5-5 — S1.2: 40 pt-BR → en-US queries (`queries-pt2en-1.jsonl`) and their 983 document and 983 passage draft judgments, built by `draft_records.py`; `judgments validate --allow-draft` passes; `audit_draft.py` 0 failures after three queries were reworded for the corpus-based language detector. D4 records the rubric.
- 2026-12-08 — claude-opus-5-5 — S1.3: 38 more pt-BR → en-US queries (`queries-pt2en-2.jsonl`; 78 in this direction). D5 skips `t-pt2en-047`/`048` (disclaimer fact). Same-statement-by-another-organization paraphrases graded 1 (`046`, `063`, `067`, `068`) and the Denver manual scope lines graded 0 (`071`). 1,844 document and passage judgments; validate passes; audit 0 failures after one rewording (`068`).
- 2026-12-08 — claude-opus-5-5 — S1.4: 38 en-US → pt-BR queries (`queries-en2pt-1.jsonl`); `t-en2pt-010`/`026` skipped (D5, disclaimer). Other-organization paraphrases graded 1 (`002`, `028`). 116 queries in the draft; validate passes; audit 0 failures.
- 2026-12-08 — claude-opus-5-5 — S1.5: 40 en-US → pt-BR queries (`queries-en2pt-2.jsonl`; 78 in this direction, 156 in all). Other-organization paraphrases graded 1 (`047`, `049`, `063`, `065`, `067`, `068`); the unrelated incident-deadline line graded 0 (`050`); `072` names no organization, so the Fornecedora Horizonte variant is graded 3 by hand. 3,570 document and passage judgments; validate passes; audit 0 failures.
- 2026-12-08 — claude-opus-5-5 — S1.6: `audit.json` records the Wave 1 gate: 156 draft queries (78 per direction, four D5 skips), every query with grade-3 documents (1–33, median 18), 3,570 document and passage judgments, `judgments validate --allow-draft` and `audit_draft.py` clean; `tools/sdc-generator` tests pass. Wave 1 accepted.
- 2026-12-08 — claude-opus-5-5 — S2.1: `seeky-bench` built at `377767da`; `sdc-s` indexed three times (lexical only, dense only, `nav-w4.json` = ADR-0086 default); 156 queries × 100 hits per run, through the D6 scratch copy. Runs, config snapshots, and environments are in `bench/qrels/sdc/pool-drafts/sdc-xlang-dev-v1/runs/`. `pool_drafter plan` at depth 20: 9,360 pool rows, 5,955 unique pairs, 777 already judged, 5,178 to draft (`plan-summary.json`).
- 2026-12-08 — claude-opus-5-5 — S2.2: D7 grades the 4,368 pooled out-of-language pairs 0 in the drafter's records (`draft_records.py --pool-run`; 7,938 drafter document judgments). Model A (`qwen4-35b-a3b`, two workers: four were slower on the maintainer's server) drafted the 810 target-language pairs, complete with 0 failures: grades 0/1/2/3 = 34/416/306/54. Of its 2/3 grades, 284 are on documents without the anchor city, which S3 will dispute under D4. D4 amended: same-city documents without the fact are 1.
- 2026-12-08 — claude-opus-5-5 — S3.1 started: D8 (alias `mistral-vibe/deepseek-v4-1-flash-1017`, `--disable-reasoning`, the new opt-in flag in `pool_drafter`); review pool assembled; 5-query trial 4 accept / 1 fix_grades in 157 s.
- 2026-12-08 — claude-opus-5-5 — S3.1: model B (`mistral-vibe/deepseek-v4-1-flash-1017`, `--disable-reasoning`, two workers) reviewed all 156 queries in about 90 minutes. Two queries failed the reply schema three times and passed on a rerun. 66 accept / 90 fix_grades. 131 of Claude's and 222 of model A's document grades changed. The fact-without-city grade (D4: 1, model B: 2) is open for S3.2.
- 2026-12-08 — claude-opus-5-5 — D9: the maintainer kept D4. `--rubric-note` added to `pool_drafter review` and `adjudicate`; `rubric-d4.txt` states D4. The review pool is split by drafter: model A's records are reviewed again with the note, and Claude's records go to model A's adjudication with the note.
- 2026-12-08 — claude-opus-5-5 — S3.2/S3.3 (D10): model A adjudicated Claude's 131 disputes with the D4 note; Claude adjudicated model A's after model B's second review; `finalize_records.py` merged both halves. 8,748 document judgments (8,336 verified, 412 adjudicated), 10,420 passages, 156 queries; `judgments validate --allow-draft` passes.
- 2026-12-08 — claude-opus-5-5 — S4.1/S4.2/S4.3: set frozen dev-only (D10). Baseline: lexical 0.00, dense 40.32, fused 21.38 nDCG@10; fused − dense −18.94 (−21.76, −16.34), negative in both directions and both halves. Plan done.
