# pool-drafter (development tooling)

Builds the SPEC-0004 §5.6 depth-20 pool of a set of TREC runs against a
published SDC judgment set, drafts a candidate judgment for every pooled
`(query, document)` pair that has no judgment yet, and verifies those drafts
with the committed prompt v1 under a **different** model family. It is the
drafting and reviewing half of `sdc-v2` (SPEC-0004 R20, R21, R24). Nothing here
ships; no engine crate imports it; standard library only.

`qrels-drafter` stays offline (ADR-0028, its network-boundary test). This tool
is the separate hosted drafter that ADR-0028 allows **for synthetic,
redistributable corpora only**. Never point it at real or private documents.

## What it writes

Into `--output` for `plan`/`draft`/`emit`:

| File | Content |
|---|---|
| `pools.draft.jsonl` | one `origin: run` row per system hit through `--depth` (SPEC-0004 §4.6 schema; `passage_id` null for document-only runs) |
| `qrels.draft.documents.jsonl` | one draft document judgment per unjudged pooled pair |
| `qrels.draft.passages.jsonl` | the passage judgments behind each draft (evidence for grades 1–3) |
| `responses.jsonl` | resumable cache of model replies (grade, passages, labels, one-line reason) |
| `draft-summary.json` | drafter identity, brief version and hash, run file hashes, pool counts, grade counts, completeness |

Every draft carries `drafted_by: llm:<model-id>@<revision>`,
`llm_prompt_sha256` = the hash of the committed
[pool judgment brief](../../docs/benchmarks/pool-judgment-brief.md),
`state: draft`, and `verified_by: []`. A different model reviews them with
[`judgment-review-prompt.md`](../../docs/benchmarks/judgment-review-prompt.md)
(ADR-0026); the drafter never verifies its own drafts.

`review` writes the prompt-v1 log (to `--output`, conventionally
`bench/qrels/sdc/reviews/<set>.<reviewer>.prompt-v1.jsonl`) and its resumable
reply cache (`review-responses.jsonl` in `--pool`, or `--cache`). It never
touches the draft files: `qrels-drafter apply-review` applies the log.

Replies are validated before they are kept (grade 0–3, only listed passage ids,
grades 1–3 need positive evidence, grade 0 carries none, exploratory 2/3 need
snake_case subtopic labels). An invalid reply is retried with the specific
correction, up to three times; a pair that still fails stays missing and is
retried on the next run.

## Usage

```powershell
$env:PYTHONPATH = "tools/pool-drafter"
$R = "docs/benchmarks/results/2026-11-30-baseline-b0"
$runs = @(
  "--run", "b0-poc-lexical:b0-mtime-lexical=$R/quality-mtime-lexical-dev/run.trec",
  "--run", "b0-poc-cpu:b0-mtime-cpu=$R/quality-mtime-cpu-dev/run.trec",
  "--run", "b0-dense-only:b0-dense-only=$R/quality-dense-only-dev/run.trec"
)

# 1. Count the pool (offline).
python -m pool_drafter plan --judgment-set bench/qrels/sdc/sdc-v1 --split dev `
  --corpus <sdc-s tree> --output <out> @runs

# 2. Draft. The key is read only from the environment, never from argv.
$env:SEEKY_DRAFT_API_KEY = "<key>"
python -m pool_drafter draft --judgment-set bench/qrels/sdc/sdc-v1 --split dev `
  --corpus <sdc-s tree> --output <out> @runs `
  --base-url <OpenAI-compatible URL ending in /v1> --model <endpoint model name> `
  --drafted-by llm:<model-id>@<immutable-revision> --new-set-id sdc-v2 `
  --workers 16          # at most 16 (the endpoint vLLM MAX_SEQS); --limit 40 for a trial

# 3. Rebuild the files from the cache without calling the model.
python -m pool_drafter emit ... (same arguments as draft, without --base-url)

# 4. Review every draft with prompt v1, offline-side effects only (the log).
python -m pool_drafter review --judgment-set bench/qrels/sdc/sdc-v1 --split dev `
  --pool <out> --corpus <sdc-s tree> `
  --output bench/qrels/sdc/reviews/sdc-v2.<reviewer>.prompt-v1.jsonl `
  --base-url <OpenAI-compatible URL ending in /v1> --model <endpoint model name> `
  --reviewed-by llm:<other-model-id>@<YYYY-MM-DD> --workers 4 --limit 10
```

- `--run SYSTEM_ID[:RUN_ID]=PATH`: the system id is what the judgment set's
  `test_pool_system_ids` names; give an explicit `RUN_ID` when two runs share
  a TREC tag (the tool refuses a shared run id, because it is part of the pool
  uniqueness key).
- `--split test` accepts only the systems in `test_pool_system_ids`.
- The corpus `manifest.json` hash must be one of the set's
  `compatible_corpus_hashes`.
- `--drafted-by` must name the real model and an immutable revision; the
  endpoint alias (for example a LiteLLM model name) is refused as the revision
  (ADR-0028 decision 2).
- Exit codes: 0 complete, 3 incomplete (pairs or queries still missing), 2 error.

### review

A hosted reviewer has no file access, so each query is **one self-contained
request**: the prompt v1 text as the system message, and one JSON object with
the query, its draft document and passage grades, and the text, passages,
cluster/version facts, and filter booleans of exactly the documents it
drafted. The request is deterministic and bounded (`--document-chars`,
`--passage-chars`, `--evidence-chars`), carries no path, and is keyed into the
cache by its own hash, so a changed draft or corpus re-reviews and an unchanged
one is skipped.

Consequences of inline evidence, disclosed rather than hidden:

- The reviewer cannot search the corpus outside the pooled documents, so the
  Step 2 "did the draft miss a relevant document" check is not performed by
  this pass and `missing_documents` stays empty. A missing judgment is found by
  the assembly step or a human, not here.
- `mixed_semantic_metadata` filters are decided from the booleans the tool
  computes (`extension`, `folder_prefix`, `modified_after`, `modified_before`),
  not from a path. An unsupported filter key is refused, never silently
  unchecked.

The reply is validated against the v1 OUTPUT schema and the draft: the verdict
enum, grades 0–3, `draft_grade` equal to the draft, only ids from that query's
draft, at least one evidence passage for a 2 or 3 with a positive passage
grade, snake_case labels for an exploratory 2 or 3, an "accept" only when
nothing changed and every check is true, and a non-empty `notes`. An invalid
reply is retried with the correction up to three times.

`--reviewed-by` must be `llm:<model-id>@<pinned revision or YYYY-MM-DD>`; the
run is refused when that model's family or id is the drafter's (`llm:
thinkingmachines/Inkling-2-Mini@…` vs `llm:Inkling-2-Mini@…` both count), which
is ADR-0026's self-verification rule enforced before the first request. Only
`state: draft` rows are reviewed: a `verified` or `rejected` row is skipped and
counted, and any other state is refused. The log is not applied here.

## Where the results are

The `sdc-v2` dev pool is drafted into
[`bench/qrels/sdc/pool-drafts/sdc-v2/dev/`](../../bench/qrels/sdc/pool-drafts/README.md)
and committed there. `scripts/run-sdc-v2-dev.ps1` holds the exact run list
and drafter identity for it (`-Mode plan|draft|emit`, re-run to resume); it
reads the key and endpoint from `SEEKY_DRAFT_API_KEY` and
`SEEKY_DRAFT_BASE_URL`. That README lists each pool directory, its drafter, and
the next steps (review, assembly, publication). Decision and system choice:
decision log D-0104.

`scripts/run-sdc-v2-dev-review.ps1` runs `review` on that pool with the same
key and endpoint (`-Model`, `-ReviewedBy`, `-Output`, `-Workers`, `-Limit`);
re-run it to resume. Its log goes to `bench/qrels/sdc/reviews/` and is applied
only by `qrels-drafter apply-review`, after which the reviewer's own changed
records still need a second reviewer.

## Tests

```powershell
python -m unittest discover -s tools/pool-drafter/tests
```

Hermetic: synthetic fixtures in a temporary directory and a fake model client;
no network. `test_pool_drafter.py` covers pooling and drafting;
`test_review.py` covers the one-query prompt (its query, its drafts, its
inline evidence, no paths), the prompt-v1 row shape, the invalid-reply matrix,
the retry and resume paths, the worker cap, the self-review refusal, and the
exit codes 0/2/3.
