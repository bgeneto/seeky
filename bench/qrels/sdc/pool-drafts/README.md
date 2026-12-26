# SDC pool drafts

Draft judgments for the SPEC-0004 §5.6 depth-20 run pools, written by
[`tools/pool-drafter`](../../../../tools/pool-drafter/README.md). Nothing here
is benchmark-eligible: every record is `state: draft` with `verified_by: []`
until a reviewer of a different model family verifies it (ADR-0026, ADR-0028).

| Directory | Judgment set | Split | Drafter | Status |
|---|---|---|---|---|
| `sdc-v2/dev/` | `sdc-v2` (supersedes `sdc-v1`) | dev | `llm:thinkingmachines/Inkling-2-Mini@c9d028302cd0f035fdf8e7e91f089a4ce94d2195`, brief v1 | draft complete 2026-11-30: 9,288 pairs, 0 missing, grades 0:4143 1:4406 2:448 3:291; review stopped at 109/302 on HTTP 402 (D-0115), rejects not applied (D-0116) |
| in the private repository `seeky-bench-data` | `sdc-desk-v1` | dev and test | `llm:deepseek-v4.1-flash@2026-12-26`, brief v2 | draft complete 2026-12-26: 11,126 pairs, 0 missing, grades 0:10623 1:484 2:8 3:11; the second check by `llm:qwen4-35b-a3b@2026-12-26` is not finished |

Decision and system choice: [decision log D-0104](../../../../docs/archive/plans/decision-log.md).

The questions, the pool, and every answer of the models for `sdc-desk-v1` are in the
private repository `seeky-bench-data` of the maintainer, under the paths of this one
(plan `2026-12-25-search-ranking`, D31). Its `README.md` says how to go on without
asking a model again.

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

### Rebuild the committed drafts

Both directories were made with brief v1. The brief is part of the key of every
cached reply, and the brief in `docs/benchmarks/` is newer. Take v1 from the Git
history and give it to `emit`:

```powershell
git show 48ee48d8:docs/benchmarks/pool-judgment-brief.md > <temp>/brief-v1.md
$env:PYTHONPATH = "tools/pool-drafter"
python -m pool_drafter emit --brief <temp>/brief-v1.md --output <directory> ...
```

Take `--drafted-by`, `--model` (`endpoint_model_alias`), `--depth`, `--split`,
`--new-set-id` (`judgment_set_id`), and the runs from `draft-summary.json`. For
`sdc-v2/dev/`, `tools/pool-drafter/scripts/run-sdc-v2-dev.ps1 -Mode emit` does
all of this. When a reply is missing, for example with the newer brief, `emit`
writes nothing and says how many are missing.
