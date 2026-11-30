# pool-drafter (development tooling)

Builds the SPEC-0004 §5.6 depth-20 pool of a set of TREC runs against a
published SDC judgment set, and drafts a candidate judgment for every pooled
`(query, document)` pair that has no judgment yet. It is the drafting half of
`sdc-v2` (SPEC-0004 R24). Nothing here ships; no engine crate imports it;
standard library only.

`qrels-drafter` stays offline (ADR-0028, its network-boundary test). This tool
is the separate hosted drafter that ADR-0028 allows **for synthetic,
redistributable corpora only**. Never point it at real or private documents.

## What it writes

Into `--output`:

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
- Exit codes: 0 complete, 3 incomplete (pairs still missing), 2 error.

## Where the results are

The `sdc-v2` dev pool is drafted into
[`bench/qrels/sdc/pool-drafts/sdc-v2/dev/`](../../bench/qrels/sdc/pool-drafts/README.md)
and committed there. `scripts/run-sdc-v2-dev.ps1` holds the exact run list
and drafter identity for it (`-Mode plan|draft|emit`, re-run to resume); it
reads the key and endpoint from `SEEKY_DRAFT_API_KEY` and
`SEEKY_DRAFT_BASE_URL`. That README lists each pool directory, its drafter, and
the next steps (review, assembly, publication). Decision and system choice:
decision log D-0104.

## Tests

```powershell
python -m unittest discover -s tools/pool-drafter/tests
```

Hermetic: synthetic fixtures in a temporary directory and a fake model client;
no network.
