# `sdc-v1` second review (operational)

- **Status:** operational, not binding. SPEC-0004, ADR-0026, ADR-0028, and
  [`judgment-review-prompt.md`](judgment-review-prompt.md) win where they
  differ.
- **Date:** 2026-11-28, after WP-1.4 C1–C4.

`sdc-v1` cannot be frozen until every record that is still `state: draft` is
verified or rejected by a reviewer other than its drafter. This page defines
that queue and how to hand it to a reviewer model.

## The queue

| Batch | Records | Drafted by | May review | May not review |
|---|---|---|---|---|
| A — semantic replacements (C4) | 155 queries `q-sdc-v1-000901`–`001055` with their 35,859 document and 49,892 passage judgments | `llm:claude-opus-5-5@claude-opus-5-5` | a human, `google-neon`, or any other pinned model | Opus |
| B — first-review corrections | 2,066 document and 2,312 passage judgments on already-reviewed queries | `llm:google-neon@google-neon-2026-11-28` | a human, Opus, or any other pinned model | google-neon |

Select each batch by provenance, not by ID: every row with
`provenance.state == "draft"` and the batch's `drafted_by`. All other rows are
already `verified` or `rejected` and are out of scope.

## How to run it

1. Give the reviewer the corpus (`sdc-s`, hash `3dbc2e22…`, built with
   `tools/sdc-generator` from `bench/corpora/sdc/profiles/sdc-s.json`) and
   `bench/qrels/sdc/drafts/sdc-v1/`.
2. Give it [`judgment-review-prompt.md`](judgment-review-prompt.md) v1
   unchanged, preceded by this scope note:

   ```text
   SCOPE: review only the records whose provenance.state is "draft" and whose
   drafted_by is <batch drafter>. For batch B the query itself is already
   verified: judge only the listed document and passage records, and use
   "accept" or "fix_grades". For batch A apply the full procedure; the
   conceptual, cross_language, and exploratory documents were judged by
   exhaustive discovery, so check the intent and the grade rules, and sample
   the holders of each answer statement rather than reading every one.
   ```

3. Save its JSON Lines output as
   `bench/qrels/sdc/reviews/sdc-v1.<model-id>.prompt-v1.jsonl` (append a
   suffix such as `-batch-a` if one model reviews both batches separately).
4. Apply the verdicts from `tools/qrels-drafter`:

   ```powershell
   python -m qrels_drafter apply-review `
     --corpus <sdc-s> --set ../../bench/qrels/sdc/drafts/sdc-v1 `
     --review ../../bench/qrels/sdc/reviews/sdc-v1.<model-id>.prompt-v1.jsonl `
     --reviewer llm:<model-id>@<revision>
   ```

   Only `draft` records change. `accept` verifies the query's draft records;
   `reject` rejects a draft query and its records; `fix_grades` verifies the
   unchanged records and turns every changed or added record into the
   reviewer's own draft (it needs yet another reviewer); `fix_query` and
   `needs_adjudication` change nothing and are listed in the summary. The
   command refuses the whole log, writing nothing, if the reviewer drafted
   any record it would verify.
5. Run `python -m qrels_drafter resplit --set bench/qrels/sdc/drafts/sdc-v1`
   (it refuses odd strata: add or reject one draft first), then
   `judgments validate --allow-draft`, and, once nothing is `draft`,
   `judgments freeze-split`.

The minimum is 30 queries per category per split. After `resplit` the set has
34–54 per split in every category (`resplit` rebalances after rejections), so
batch A can lose up to 14 conceptual, 8 cross_language, and 10 exploratory
queries without new drafts, provided every stratum stays even.

## Outcome (2026-11-28)

- `llm:deepseek-flash@2026-11-28` reviewed both batches
  (`bench/qrels/sdc/reviews/sdc-v1.deepseek-flash.prompt-v1.jsonl`): batch A
  149 accept and 6 fix_grades, batch B all 177 accepted. The fixes grade the
  xlsx tables that list the steps (`Unpack and inspect`, `Fasten the
  bracket`, …) or the invoice line items 3 for the installation-step and
  cost-kind queries, and grade the bare `Configure the network` step 2 for
  the two network queries (a partial answer; the label is approximate).
- `llm:claude-opus-5-5@claude-opus-5-5` accepted those 1,021 records
  (`sdc-v1.claude-opus-5-5.deepseek-fixes.prompt-v1.jsonl`).
- `resplit` moved nothing; `judgments freeze-split` froze 720 queries, 360
  dev / 360 test, and `judgments publish` wrote `bench/qrels/sdc/sdc-v1/`
  (SPEC-0004 0.8: run pooling is deferred to `sdc-v2`).

Policy recorded by the review: a document's title or file name is not
evidence. Exploratory grade-0 rows may have a title that names the queried
genre (for example `Installation Guide` for an installation-steps query)
when the body lacks the aspects; a bare table value (an amount, `10
years`) is not evidence either, while a table row that states a step or a
cost kind is.
