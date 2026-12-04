# SDC pool drafts

Draft judgments for the SPEC-0004 §5.6 depth-20 run pools, written by
[`tools/pool-drafter`](../../../../tools/pool-drafter/README.md). Nothing here
is benchmark-eligible: every record is `state: draft` with `verified_by: []`
until a reviewer of a different model family verifies it (ADR-0026, ADR-0028).

| Directory | Judgment set | Split | Drafter | Status |
|---|---|---|---|---|
| `sdc-v2/dev/` | `sdc-v2` (supersedes `sdc-v1`) | dev | `llm:thinkingmachines/Inkling-2-Mini@c9d028302cd0f035fdf8e7e91f089a4ce94d2195`, brief v1 | draft complete 2026-11-30: 9,288 pairs, 0 missing, grades 0:4143 1:4406 2:448 3:291; review stopped at 109/302 on HTTP 402 (D-0115), rejects not applied (D-0116) |

Decision and system choice: [decision log D-0104](../../../../docs/archive/plans/decision-log.md).

Each directory holds:

| File | Content |
|---|---|
| `pools.draft.jsonl` | the run pool rows (`origin: run`, rank 1-20, system and run ids) |
| `qrels.draft.documents.jsonl` | one draft document judgment per pooled pair `sdc-v1` did not judge |
| `qrels.draft.passages.jsonl` | the passage judgments behind those drafts |
| `responses.jsonl` | the resumable model-reply cache (grade, evidence, one-line reason) |
| `draft-summary.json` | drafter, brief hash, run file hashes, pool counts, grade counts, completeness |

Next steps after a directory is complete:

1. Review every draft with
   [`judgment-review-prompt.md`](../../../../docs/benchmarks/judgment-review-prompt.md)
   using a model that is **not** the drafter's family; write the review to
   `bench/qrels/sdc/reviews/`.
2. Assemble the `sdc-v2` draft set (the `sdc-v1` queries and verified
   judgments carried over, plus the reviewed pool judgments), validate it with
   `sdc_generator judgments validate`, then freeze and publish.
3. Re-run the B0 quality comparisons on `sdc-v2` and report the new unjudged
   rate.

If a run is interrupted, re-run the same `pool-drafter draft` command: the
cache resumes where it stopped. `emit` rebuilds the files without calling the
model.
