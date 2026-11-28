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
4. Apply the verdicts: `accept` sets the rows to `verified` with the reviewer
   in `verified_by`; `reject` sets the query and its rows to `rejected`;
   `fix_grades` and `fix_query` records become the reviewer's own drafts and
   need yet another reviewer.
5. Run `python -m qrels_drafter resplit --set bench/qrels/sdc/drafts/sdc-v1`
   (it refuses odd strata: add or reject one draft first), then
   `judgments validate --allow-draft`, and, once nothing is `draft`,
   `judgments freeze-split`.

The minimum is 30 queries per category per split. After `resplit` the set has
34–54 per split in every category (`resplit` rebalances after rejections), so
batch A can lose up to 14 conceptual, 8 cross_language, and 10 exploratory
queries without new drafts, provided every stratum stays even.
