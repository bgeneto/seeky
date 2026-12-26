# pool-drafter (development tooling)

Builds the SPEC-0004 §5.6 depth-20 pool of a set of TREC runs against a
published SDC judgment set, drafts a candidate judgment for every pooled
`(query, document)` pair that has no judgment yet, verifies those drafts
with the committed review prompt under a **different** model family, and
adjudicates the disputes that review leaves with a **third** family. It is the
drafting, reviewing, and adjudicating half of `sdc-v2` (SPEC-0004 R20, R21,
R24). `review-questions` checks the questions of a desk draft (R31, R32).
Nothing here ships; no engine crate imports it; standard library only.

`qrels-drafter` stays offline (ADR-0028, its network-boundary test). This tool
is the separate hosted drafter that ADR-0028 allows for synthetic texts, and
ADR-0108 for public texts that anyone may pass on, after a decision of the
maintainer for the corpus. Never point it at the documents of a person.

It also writes the questions of `sdc-desk-v1` that no rule can make
(`draft-questions`, SPEC-0004 R31), about synthetic files only.

For the pool of `sdc-desk-v1`, `check-others` asks a model about the files that
are not synthetic (SPEC-0004 §5.6): one on this computer, or a hosted one with
`--all-sources`. That flag needs a decision of the maintainer for the corpus, and
never holds for the files of a person (ADR-0108).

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

`review` writes the review log (to `--output`, conventionally
`bench/qrels/sdc/reviews/<set>.<reviewer>.prompt-v2.jsonl`) and its resumable
reply cache (`review-responses.jsonl` in `--pool`, or `--cache`). It never
touches the draft files: `qrels-drafter apply-review` applies the log.

Replies are validated before they are kept (grade 0–3, only listed passage ids,
grades 1–3 need positive evidence, grade 0 carries none, exploratory 2/3 need
snake_case subtopic labels). An invalid reply is retried with the specific
correction, up to three times; a pair that still fails stays missing and is
retried on the next run.
An endpoint that is busy may say how long to wait (`Retry-After`): the next
attempt waits that long, at most five minutes. When it pauses a model again and
again, use fewer `--workers`.

`adjudicate` writes the adjudication log (conventionally
`bench/qrels/sdc/reviews/<set>.adjudication-v1.jsonl`) and its resumable reply
cache (`adjudication-responses.jsonl` in `--pool`, or `--cache`).
`apply-adjudication` writes a **new** directory:

| Path | Content |
|---|---|
| `qrels.draft.documents.jsonl` | the pool's rows with each adjudicated grade and its new provenance |
| `qrels.draft.passages.jsonl` | the pool's passage rows, with the drafts behind a decided document verified |
| `queries.draft.jsonl` | the pool's queries, with an adjudicated `needs_adjudication` query decided |
| `judgment-set.json`, `pools.draft.jsonl` | copied unchanged from the pool |
| `adjudication-summary.json` | adjudicator, participants, applied pairs, unresolved pairs, state counts |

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
# emit writes nothing when a reply is missing; --partial writes what there is.

# 4. Review every draft with the review prompt, offline-side effects only (the log).
python -m pool_drafter review --judgment-set bench/qrels/sdc/sdc-v1 --split dev `
  --pool <out> --corpus <sdc-s tree> `
  --output bench/qrels/sdc/reviews/sdc-v2.<reviewer>.prompt-v2.jsonl `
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
- **`emit` never loses judgments by accident.** A cached reply is for one brief,
  drafter, model, and document text. When a requested reply is missing, `emit`
  writes nothing and says how many are missing. `draft` with missing replies
  writes what came from the model, unless a judgment that is in the output
  would be gone: then it writes nothing, says how many, and ends with code 3.
  `--partial`, for both, writes the judgments that there are.
  `bench/qrels/sdc/pool-drafts/README.md` says how to rebuild the committed
  drafts.
- **A reviewed output is not written over.** After `apply-review`, `draft` and
  `emit` refuse the directory, before any request: they would write every record
  as a draft again. Use another `--output`.

### What leaves the machine

Without `--all-sources` a hosted model reads synthetic files only (ADR-0028,
ADR-0108, SPEC-0004 §5.5). `draft`,
`review`, `adjudicate`, and `review-questions` send a document only when its
source set (`source_set_id` in `corpus.jsonl`) has only `synthetic` items in
`bench/corpora/sdc/sources/`. An unknown or missing source set is an error.
`draft`, `review`, and `adjudicate` then stop before the first request and name
the number of files and their source sets; `review-questions` leaves the
questions out. `--all-sources` sends all files and says so on standard error:
use it only for a model on this computer, or after a decision of the maintainer.
The pool of `sdc-desk-v1` can hold any file: see the next section for the two
commands that send no file of another source to a hosted model. `draft-questions`
reads synthetic files only and has no such option.

The base URL must be `http://` or `https://` with a host, without a user name.
No error of the client shows the URL or the key, and a redirect does not take
the key to another host.

### The pool of a question about an invented file

The `conceptual`, `two_languages`, and `code` questions of `sdc-desk-v1` are
about synthetic files. A rule drafts every pooled pair with a file that is not
synthetic: it does not answer, grade 0 (SPEC-0004 §5.6). Two commands, in this
order, with the same corpus and `--file-chars`. The first one runs on the set of
drafts, the second one after `freeze-split`. `trim` has removed questions by then,
and `draft` refuses a list for a question that the set does not have: make the lists
again for the set as it is (`seeky-bench blind --lists`, with the same index).
The answers of the check stay valid:

```powershell
$env:PYTHONPATH = "tools/pool-drafter"
$pool = @("--judgment-set", "<draft set>", "--split", "all", "--corpus", "<sdc-desk tree>",
  "--kinds", "conceptual,two_languages,code", "--lists", "app=<lists.json>")   # one --lists per system

# 1. A model checks the rule, one pair in each request. A hosted model needs --all-sources.
python -m pool_drafter check-others @pool --output <checks> `
  --base-url http://127.0.0.1:8099/v1 --model <model name> --checked-by llm:<model-id>@<revision>
  # --workers 1..16, --questions N (the first N of each kind and split, for a trial), --timeout

# 2. The hosted drafter reads the synthetic files; the other pairs get the grade of the rule.
python -m pool_drafter draft @pool --output <out> --others-checked <checks> `
  --new-set-id <set id> --drafted-by llm:<model-id>@<revision> --model <endpoint model name> `
  --base-url <OpenAI-compatible URL ending in /v1>
```

- `check-others` sends only files that are not synthetic. Without `--all-sources`
  they go only to a loopback address (`localhost`, `127.x.x.x`, `[::1]`), past any
  proxy, and `SEEKY_DRAFT_API_KEY` is not sent. It refuses a set in which a question
  has a judged target that is not synthetic.
- Only the grade of a reply is read. A model on this computer gets `max_tokens` 16
  and does not reason first; a hosted one answers in full.
- `<checks>/checks.jsonl` has one line for each answer, so a stopped run goes on.
  An answer holds for one brief, checker, model, question text, and file text.
- When every pair has an answer, `<checks>/rejects.jsonl` has a `reject` row for
  each question with a grade above 0, for `qrels-drafter apply-review`, and
  `<checks>/check-summary.json` has the numbers. Such a question leaves the set.
  On a question that is already verified, `apply-review` records a disagreement,
  and a third reviewer decides it. When answers are missing, the exit code is 3
  and neither file is written.
- `draft` and `emit` take `--others-checked`. They stop before the first request
  when such a pair has no answer or a grade above 0. `--questions` is for a
  trial only: `draft` needs an answer for every pair.
- The rows of the rule have `drafted_by: tool:pool-drafter@<version>`, `state:
  verified`, and the checker in `verified_by`. `review` reads drafts only, so a
  hosted model can review the pool.

### draft-questions

A model writes searches of three kinds, one file in each request, with the
[desk question drafting brief](../../docs/benchmarks/desk-question-drafting-brief.md)
as the system message.

```powershell
$env:PYTHONPATH = "tools/pool-drafter"
$env:SEEKY_DRAFT_API_KEY = "<key>"          # or SEEKY_DRAFT_BASE_URL for --base-url
python -m pool_drafter draft-questions --corpus <sdc-desk tree> `
  --kinds conceptual,two_languages,code --per-file 2 --output <out>/questions.json `
  --base-url <URL ending in /v1> --model <endpoint model name> `
  --drafted-by llm:<model-id>@<revision>
  # --seed <seed> --workers 16 --limit 10 (files of each kind) --cache <file>
```

- **Files.** Only those of a source set in `bench/corpora/sdc/sources/` whose
  items all have the origin `synthetic`; an unknown source set stops the run. No
  flag widens this. `conceptual` and `two_languages` take prose formats in
  Portuguese or English (no data, log, or configuration format); `code` takes
  source code. One file of each set of equal bytes or equal text.
- **Language of the searches.** `conceptual`: of the file. `two_languages`: the
  other of Portuguese and English. `code`: they take turns.
- **Checks**, sent back as a correction, three attempts for each file: the
  number of searches; a passage of the file that is no heading; one line of two
  to seven words; no question mark, quotes, or word that the search reads as a
  filter or a minus; for `conceptual` no number; for `conceptual` and
  `two_languages` at most half of the words of four letters or more stand in the
  file (first five letters, without case and accents); for `code` no identifier
  of the file (`_`, or a capital inside a word of mixed case). A search that
  another file has is asked again from the later file.
- **Output**, written in one step, in the shape of `seeky-bench desk-questions`:
  kind by kind, the first searches of all files before the second ones. A file
  that never passed is left out, and the exit code is 3. The summary has counts
  only. Accepted replies are cached in `<output>.responses.jsonl`.

### Lists as runs, and a draft as the set

`plan`, `draft`, `emit`, and `review` also take:

- `--lists SYSTEM_ID[:RUN_ID]=PATH`, a file of `seeky-bench blind`, beside or in
  place of `--run`. The place of a file is its rank. The run id is the system id
  unless it is given. A file that the corpus does not have, a query that the set
  does not have, another text, or lists shorter than `--depth` are refused.
- A set in the state `draft` or `split_frozen` as `--judgment-set`; `--split
  all` takes both splits. With test queries, the systems must be in
  `test_pool_system_ids`.
- `--kinds conceptual,two_languages,code`: only queries of these kinds.

With `--lists`, no pooled file is left out, and `--file-chars` (default 8000)
limits each one. A longer file is sent as the passages of its hits and their
neighbours (`review`: also those that the draft cites, and not the start of its
text). `draft` marks such a file with `document.excerpt`, and keys its cache on
the passages that it sends. When the files of one query would still pass
`--evidence-chars` in `review`, each gets an equal share of it.

A file without text (`picture`, `empty-pdf`) goes to the model with an empty
list of passages, and only grade 0 is accepted for it.

A draft set with `split_by: family` answers a question with any copy of a file.
There the pooled files with one `content_sha256` are one target:

- The judge and the reviewer see only the copy with the smallest document ID,
  with the hits of all copies.
- `emit` and the review log give every pooled copy the same grade and the same
  provenance, and its own passages at the same places.
- `emit` also writes `judgment-set.json` (state `draft`, no `split_by`) and the
  pooled questions as `queries.draft.jsonl`, so `qrels-drafter apply-review`
  works on the output directory. `--output` must not be the set itself.

A grade that a reviewer changes is that reviewer's draft. A second `review` by
a third model family verifies it (`adjudicate` reads only a published set).
`sdc-generator judgments add-pool` then takes the output directory.

### review

A hosted reviewer has no file access, so each query is **one self-contained
request**: the text of the review prompt as the system message, and one JSON object with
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

The reply is validated against the OUTPUT schema of the prompt and the draft: the verdict
enum, grades 0–3, `draft_grade` equal to the draft, only ids from that query's
draft, at least one evidence passage for a 2 or 3 with a positive passage
grade, snake_case labels for an exploratory 2 or 3, an "accept" only when
nothing changed (it may list the grades it confirms) and every check is true,
and a non-empty `notes`. An invalid
reply is retried with the correction up to three times.

`--reviewed-by` must be `llm:<model-id>@<pinned revision or YYYY-MM-DD>`; the
run is refused when that model's family or id is the drafter's (`llm:
thinkingmachines/Inkling-2-Mini@…` vs `llm:Inkling-2-Mini@…` both count), which
is ADR-0026's self-verification rule enforced before the first request. Only
`state: draft` rows are reviewed: a `verified` or `rejected` row is skipped and
counted, and any other state is refused. The log is not applied here.

### adjudicate

`qrels-drafter apply-review` leaves two kinds of record undecided: a
`fix_grades` change becomes the reviewer's own draft, and a
`needs_adjudication` query is untouched. SPEC-0004 §5.5 requires a
disagreement that enters a frozen set to be adjudicated, so a **third** model,
outside the Thinking Machines and DeepSeek families, decides exactly those
records.

```powershell
$env:PYTHONPATH = "tools/pool-drafter"
$env:SEEKY_DRAFT_API_KEY = "<key>"          # or SEEKY_DRAFT_BASE_URL for --base-url

# 5. Decide every changed / undecided record with a third model (the log only).
python -m pool_drafter adjudicate `
  --judgment-set bench/qrels/sdc/sdc-v1 --split dev `
  --pool bench/qrels/sdc/drafts/sdc-v2 `
  --review-log bench/qrels/sdc/reviews/sdc-v2.<reviewer>.prompt-v2.jsonl `
  --corpus <sdc-s tree> `
  --output bench/qrels/sdc/reviews/sdc-v2.adjudication-v1.jsonl `
  --base-url <OpenAI-compatible URL ending in /v1> `
  --model google_ai/gemini-4-neon `
  --adjudicated-by llm:gemini-4-neon@<YYYY-MM-DD> `
  --workers 4            # 1..16; --limit 10 for a trial
  # --no-json-mode       # vLLM/xgrammar endpoints ("Failed to advance FSM"): send no response_format

# 6. Write the final qrels into a NEW directory (no network, never in place).
python -m pool_drafter apply-adjudication `
  --pool bench/qrels/sdc/drafts/sdc-v2 `
  --adjudication bench/qrels/sdc/reviews/sdc-v2.adjudication-v1.jsonl `
  --adjudicated-by llm:gemini-4-neon@<YYYY-MM-DD> `
  --reviewed-by llm:<reviewer-id>@<YYYY-MM-DD> `
  --output bench/qrels/sdc/drafts/sdc-v2-adjudicated
```

Dispute selection, from the applied log and the post-apply pool:

| Log verdict | Adjudicated |
|---|---|
| `fix_grades` | each `(query, document)` whose `grade` differs from its `draft_grade` (an evidence-only change is not a grade dispute) |
| `needs_adjudication` | every document of that query still in `state: draft` |
| `accept`, `fix_query`, `reject` | nothing |

A selected record that is no longer `state: draft`, a changed pair the pool does
not hold, a pool grade that is neither the draft's nor the reviewer's, or a
stale `needs_adjudication` query (no draft left) is refused, never guessed.

Each disputed pair is **one self-contained request**: the versioned
`adjudication-v1` instruction (in `pool_drafter/adjudicate.py`) as the system
message, and one JSON object with the query, the document text and its
passages with their current grades, the original draft grade and its reason
(read from `responses.jsonl` when the pool still has it), the reviewer's grade
and reason, and the reviewer's `query_checks` and `notes`. The prompt has no
path and no document the adjudicator may not judge. The reply is one JSON
object:

```json
{"query_id": "...", "document_id": "...", "verdict": "adjudicated | unjudgeable",
 "grade": 2, "reason": "one sentence citing the text"}
```

`unjudgeable` carries no grade and is never turned into a 0: the pair stays a
draft. The log row is written in this fixed key order:

```json
{"query_id": "q-...", "document_id": "doc-...", "draft_grade": 1,
 "review_grade": 3, "adjudicated_grade": 3, "verdict": "adjudicated",
 "notes": "the second passage states the flux directly"}
```

`review_grade` is `null` for a `needs_adjudication` record, and
`adjudicated_grade` is `null` when `verdict` is `unjudgeable`. Rows are sorted
by `(query_id, document_id)`. Replies are cached
(`adjudication-responses.jsonl`), an invalid reply is retried with the
correction up to three times, and the cache key includes the prompt hash, the
two grades, and the message, so a changed pool re-asks.

`--adjudicated-by` must be `llm:<model-id>@<YYYY-MM-DD>`, outside the Thinking
Machines and DeepSeek families (`thinkingmachines`, `inkling`, `deepseek`, …);
the run is refused before the first request otherwise, and also when the
adjudicator's family already drafted a disputed record. Exit codes: 0 every
dispute decided with a grade, 3 some pair is missing or unjudgeable, 2 error.

**Apply and provenance.** `apply-adjudication` copies the pool's
`judgment-set.json`, `queries.draft.jsonl`, `pools.draft.jsonl`, and the two
qrels files into a new directory (an existing non-empty directory is refused),
sets each adjudicated row's `grade`, appends the adjudicator to `verified_by`,
preserves `drafted_by`, `llm_prompt_sha256`, `evidence_passage_ids`, and
`subtopic_labels`, and also decides the still-draft passage judgments behind a
decided document. A grade 0 clears the evidence; a grade 1–3 keeps it and,
when the pool had none, falls back to the document's existing positive passage
judgments. A document of a query whose `state` is `rejected` becomes
`rejected`. `needs_adjudication` queries become decided once every document of
them is adjudicated.

The provenance rule is constrained by SPEC-0004 §4.6 and the generator's
validator: `adjudicated_by` is legal only with `state: adjudicated`, which
needs two distinct reviewers and a `drafted_by` that is not one of them. After
`apply-review` a `fix_grades` change *is* the reviewer's own draft, so only the
adjudicator can verify it: such a row is `state: verified` with
`adjudicated_by: null`, and the two grades live in the adjudication log. For a
`needs_adjudication` record (drafted by the drafter) `--reviewed-by` records the
v1 reviewer as the second participant, and the row is `state: adjudicated` with
`adjudicated_by` set. Both shapes pass the generator's own provenance
validation (tested).

Known gap, reported rather than hidden: an adjudication log row carries no
adjudicator identity and no prompt hash (the row schema above is fixed), so
`apply-adjudication` requires `--adjudicated-by` again and the prompt hash is
in the run summary. A future row field (`adjudicated_by`,
`adjudication_prompt_sha256`) would close it; that is a SPEC-0004 change, not a
tool change.

## review-questions

Checks the questions of a draft set that is split by family (`sdc-desk-v1`,
SPEC-0004 R31 and R32). A rule made each question from one known file, or wrote
a question that no file answers, so there is no pool to grade: the model checks
the question itself, with
[`desk-question-review-prompt.md`](../../docs/benchmarks/desk-question-review-prompt.md).

```powershell
$env:PYTHONPATH = "tools/pool-drafter"
$env:SEEKY_DRAFT_API_KEY = "<key>"          # or SEEKY_DRAFT_BASE_URL for --base-url
$set = "bench/qrels/sdc/drafts/sdc-desk-v1"
$log = "bench/qrels/sdc/reviews/sdc-desk-v1.<reviewer>.desk-v1.jsonl"

python -m pool_drafter review-questions --draft $set --corpus <sdc-desk tree> `
  --output $log --lists <blind_lists.json> `
  --base-url <OpenAI-compatible URL ending in /v1> --model <endpoint model name> `
  --reviewed-by llm:<model-id>@<YYYY-MM-DD> --workers 4 --limit 10

$env:PYTHONPATH = "tools/qrels-drafter"
python -m qrels_drafter apply-review --corpus <sdc-desk tree> --set $set `
  --review $log --reviewer llm:<model-id>@<YYYY-MM-DD>
```

- **One request for each question.** It has the question, and the file that it
  was made from: name, folders, format, title, languages, number of exact
  copies, and the first 2,000 characters of its text. The evidence passage (at
  most 1,500) goes with it only when the judgment of the passage has grade 2 or
  3: a lower grade is the text of a file whose name or title answers. For `name`
  and `no_text` it has the number of other files with that name. A question
  without an answer has its reason and the first eight
  files of its list from `seeky-bench blind`; without `--lists` it is left out.
  A list with a file that is not in the corpus is refused, since it comes from
  another index.
- **A third reviewer decides a disagreement.** A verified question with
  `disputed_by` in its provenance is asked again when neither of the two
  reviewers is `--reviewed-by`; `apply-review` writes the decision.
- **Without `--all-sources`, hosted models read synthetic files only** (ADR-0028,
  ADR-0108, SPEC-0004 §5.5). A
  question is sent only when every file that it shows comes from a source set
  whose items are all `synthetic`. `desk-public-v1` and `desk-repository-v1`
  are not. `--all-sources` sends them too: use it only for a model on this
  computer, or after a decision of the maintainer.
- **Only `state: draft` questions** are checked. A model of the family that
  drafted one of them is refused.
- **The log** has one row for each question, with `accept` or `reject`. Use one
  log for each reviewer: a run writes its log again.
- **Cache:** `<log>.responses.jsonl` beside the log (`--cache`). A run that
  stops goes on from it. It does not go into the draft directory, which takes
  no other file.
- **Summary** on stdout, one JSON line: verdicts for each kind, questions left
  out and why, already decided, missing. Exit 0 complete, 3 when a question
  that was sent has no valid reply, 2 on an error.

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
no network. `test_question_drafts.py` covers `draft-questions`; `test_lists.py`
covers lists, draft sets, long files, and files without text. `test_chain.py`
runs a desk draft from the lists to the published set.
`test_check_others.py` covers `check-others` and `--others-checked`.
`test_pool_drafter.py` covers pooling and drafting;
`test_review.py` covers the one-query prompt (its query, its drafts, its
inline evidence, no paths), the prompt-v1 row shape, the invalid-reply matrix,
the retry and resume paths, the worker cap, the self-review refusal, and the
exit codes 0/2/3. `test_adjudicate.py` covers the dispute selection (changed
grades and `needs_adjudication` only), the third-model prompt (both grades, the
review evidence, no path), the reply matrix, `unjudgeable` never becoming 0,
the retry/resume/cap paths, the Thinking Machines and DeepSeek family refusal,
the apply provenance (including the generator's own validator), the rejected
query and undecided query paths, and deterministic output.
`test_question_review.py` covers `review-questions`: what a request shows and
cuts, the gate for hosted models, the reply, the cache, the refusals, and one
run through `apply-review` and the generator's validator.
