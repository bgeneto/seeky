# qrels-drafter (development tooling)

Offline drafter for the WP-1.4 draft query and candidate-judgment set defined by
[SPEC-0004](../../docs/specs/SPEC-0004-sdc-corpus-and-judgments.md) (0.3,
R15–R27). It writes only into `bench/qrels/sdc/drafts/<set-id>/`, the quarantined
area that is never benchmark-eligible. Nothing here ships, and no engine crate
imports it.

Every record it writes is `state: "draft"` with `verified_by: []`. Tool and LLM
grades are candidate data: gate H6 (a human or, per ADR-0026, a model other than the drafter) verifies every query intent and
every relevance grade before any split can be frozen.

## Category split (SPEC-0004 4.6)

| Drafter | Categories | Provenance |
|---|---|---|
| deterministic templates | `known_item`, `exact_identifier`, `needle_in_haystack`, `mixed_semantic_metadata`, `filename_partial`, `code_search` | `tool:qrels-drafter@<version>` (0.1.0 for the original draft, 0.2.0 for records added after the first H6 review) + `tool_config_sha256` |
| local instruct model | `conceptual`, `exploratory`, `cross_language` | `llm:qwen3-0.6b@23749fef…` + `llm_prompt_sha256` |

A template may only copy corpus wording where copying is faithful (an
identifier, a filename, a needle phrase, a title, a metadata filter). Semantic
paraphrase and pt↔en translation need the model, because a copied phrase would
favour lexical retrieval. The generator's `judgments validate` enforces the same
boundary.

Every accepted LLM query passes three hard gates before it enters the draft:

1. it parses to a query (JSON, or one quoted line);
2. it is in the expected language, detected with a word-set built from the
   corpus itself (a keyword query has no function words to lean on);
3. it shares no 8-token shingle and copies no 5-token verbatim span of its
   target.

A failing attempt stays on the same target with a specific correction
instruction ("write the query only in Portuguese (Brazil)", "rewrite it with
different words…"), up to five attempts. When the budget is exhausted the
target is excluded and the deterministic anchor order backfills from another
target; the gates never relax. If a stratum cannot reach its planned count, the
run stops with an error instead of writing a short or defective draft.

`audit --set … --corpus …` re-checks every LLM query from disk and reports the
expected language, the detected language, the guard result, and failure totals;
it exits nonzero if any query is wrong-language or copying. `draft` runs the
same audit before writing, so a bad file is never produced.

## Exact model and configuration

Default profile `qwen3-0.6b` (chosen by the bake-off below):

| Field | Value |
|---|---|
| Model | Qwen3-0.6B, Apache-2.0 |
| Revision | `23749fefcc72300e3a2ad315e1317431b06b590a` |
| Weight file | `Qwen3-0.6B-Q8_0.gguf` (639,446,688 bytes) |
| Weight SHA-256 | `9465e63a22add5354d9bb4b99e90117043c7124007664907259bd16d043bb031` |
| Mode | non-thinking (`/no_think`, thinking blocks stripped defensively) |
| Decode | temperature 0.7, top-p 0.8, top-k 20, presence penalty 1.5, seed 42, 200 tokens, 8 threads |
| Runtime | llama.cpp `b12815`; the CPU x64 build produced the bake-off numbers, the optional CUDA 12.4 build (`--gpu-layers 99`) drafted the committed set |
| Prompt version | `qrels-drafter-prompts-v1` (hashed per record) |
| Seeds | draft `sdc-v1-draft-v1`, split `sdc-v1-split-v1` |

Alternative profile `qwen2.5-1.5b-instruct` (kept for comparison and reuse:
`--profile qwen2.5-1.5b-instruct`): Apache-2.0, revision
`91cad51170dc346986eccefdc2dd33a9da36ead9`, `qwen2.5-1.5b-instruct-q4_k_m.gguf`,
SHA-256 `6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e`,
greedy decoding (temperature 0, top-k 1, seed 42).

Licenses, URLs, and archive digests are in [NOTICE.md](NOTICE.md).

## Model choice (bounded bake-off, 2026-11-27)

24 fixed prompts over `sdc-s` targets: 8 `conceptual`, 8 `cross_language`
(pt↔en, both directions), 8 `exploratory`. One call per prompt (up to two
JSON-repair retries), greedy sampling for Qwen2.5 and the card's non-thinking
sampling for Qwen3. Raw rows: `bakeoff-2026-11-27.json`.

| Model | Quant | Strict JSON | No copy | Language | Mean words | Median latency | Retries | Grade probe |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| qwen2.5-1.5b-instruct | Q4_K_M | 24/24 | 23/24 | 14/24 | 4.2 | 2.12 s | 2 | 3/3 |
| qwen3-0.6b | Q8_0 | 24/24 | 21/24 | 20/24 | 5.8 | 2.7 s | 0 | 3/3 |

Decision rule, fixed before the numbers: both models must pass the validity
(≥ 23/24), no-copy (≥ 20/24), and grading (3/3) gates; then the model with
materially better language correctness (≥ 2 prompts ahead) wins; a tie goes to
the smaller, faster model.

**Decision: `qwen3-0.6b`.** Both pass every gate. Qwen3 is 6 of 24 ahead on
language correctness — Qwen2.5-1.5B answered Portuguese prompts in English and
reversed the translation direction on several `cross_language` prompts, which
would corrupt the slice this category exists to measure. The trade-off is
explicit: Qwen3 is **slower** per call (2.70 s vs 2.12 s median, including a cold
model load) and **slightly worse on no-copy** (21/24 vs 23/24). Its copy
rejections are caught by the drafting gate, retried with a correction, and
otherwise backfilled from the next anchor, so they cost latency rather than
quality. If Qwen3 could not pass the language and copy gates after its retry
budget, the fallback is the `qwen2.5-1.5b-instruct` profile for the affected
categories; it did pass, so the committed draft uses Qwen3 throughout.

The template categories are unaffected: they are tool-drafted in both profiles,
and `tool_config_sha256` does not depend on the model.

## Development acceleration (optional, not shipped)

Drafting is CPU-capable by design (`--gpu-layers 0`, the default). On a
development workstation with a discrete GPU, pass `--gpu-layers 99` and point
`--llama-cli` at the CUDA build of the same llama.cpp release to shorten the
run; the pinned model, prompts, and provenance are identical either way. The
bake-off latency table above was measured on the CPU build; the committed
`sdc-v1` draft was generated with the CUDA build (one gate-passing query measured
1.67 s per call end to end, including model load and GPU initialization).

Neither build is a product component and neither is used to claim a product
budget: ADR-0019 and the S*/I*/R* budgets stay CPU-only, and the acceleration
choices are recorded here only so the draft is reproducible. No binary is
committed.

## Setup (network used only by the explicit fetch)

```powershell
# Downloads the pinned models and runner into %LOCALAPPDATA%\seeky-dev\llm and
# verifies every SHA-256 pin. Run once; `draft` itself never opens a network.
$env:PYTHONPATH = "tools/qrels-drafter"
python -m qrels_drafter fetch-model
python -m qrels_drafter verify-model
python -m qrels_drafter verify-model --profile qwen2.5-1.5b-instruct
```

`fetch-model --dry-run` prints the pinned URLs without downloading. Nothing else
in this tool has a network code path.

## Drafting the full set

Build `sdc-s` first with the committed generator (never commit the corpus):

```powershell
$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator build `
  --profile bench/corpora/sdc/profiles/sdc-s.json `
  --seed sdc-s-v1 `
  --sources bench/corpora/sdc/sources `
  --cache "$env:LOCALAPPDATA\seeky-dev\sdc-cache" `
  --output bench/corpora/sdc/sdc-s
python -m sdc_generator verify --output bench/corpora/sdc/sdc-s
# must print 3dbc2e22c47dd221c23688a55df762d4d0ffb41cc9b3b92f28a37f51c5c6c4a4
# (1d65b8ff... before needle_mode per_document, 2026-11-28)
```

Then draft, audit, and validate:

```powershell
$env:PYTHONPATH = "tools/qrels-drafter"
python -m qrels_drafter draft `
  --corpus bench/corpora/sdc/sdc-s `
  --output bench/qrels/sdc/drafts/sdc-v1 `
  --profile qwen3-0.6b `
  --llama-cli "$env:LOCALAPPDATA\seeky-dev\llm\llama.cpp-b12815\llama-completion.exe"
# Optional development acceleration: --gpu-layers 99 with the CUDA build.

python -m qrels_drafter audit --set bench/qrels/sdc/drafts/sdc-v1 `
  --corpus bench/corpora/sdc/sdc-s

$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator judgments validate --allow-draft `
  --set bench/qrels/sdc/drafts/sdc-v1 `
  --corpus bench/corpora/sdc/sdc-s
```

`draft` regenerates the whole directory deterministically from the corpus, the
plan, and the pinned model. For a template-only smoke of the pipeline (no model),
add `--templates-only`, but that cannot satisfy the 600-query minima.

Paths in commands use environment variables only; no personal path is committed.

## Drafting the smoke subset (SPEC-0004 R26)

`--smoke` drafts the dev-only `sdc-smoke-v1` set over the committed
`bench/corpora/sdc/sdc-smoke` corpus: five queries per category, no `test`
split, `test_exposure: "not-applicable"`, and a smoke-specific
`tool_config_sha256`. It is the small set that H6 verifies first to unblock
WP-1.8 and WP-1.2; it does not replace the full `sdc-v1` campaign.

```powershell
$env:PYTHONPATH = "tools/qrels-drafter"
python -m qrels_drafter draft `
  --corpus bench/corpora/sdc/sdc-smoke `
  --output bench/qrels/sdc/drafts/sdc-smoke-v1 `
  --smoke `
  --profile qwen3-0.6b `
  --llama-cli "$env:LOCALAPPDATA\seeky-dev\llm\llama.cpp-b12815\llama-completion.exe"

python -m qrels_drafter audit --set bench/qrels/sdc/drafts/sdc-smoke-v1 `
  --corpus bench/corpora/sdc/sdc-smoke

$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator judgments validate --allow-draft `
  --set bench/qrels/sdc/drafts/sdc-smoke-v1 `
  --corpus bench/corpora/sdc/sdc-smoke
```

Every record stays `state: draft` with `verified_by: []`: H6 is still required
before `freeze-split` can publish the set.

## Replacing a rejected template category

After a review rejects a whole template category, `redraft` appends fresh tool
drafts for it and leaves every reviewed and rejected record byte-for-byte:

```powershell
python -m qrels_drafter redraft `
  --corpus bench/corpora/sdc/sdc-s `
  --set bench/qrels/sdc/drafts/sdc-v1 `
  --category known_item
```

New queries get IDs after the current maximum, splits paired inside each new
stratum, and never reuse a query text already in the set. They are
`state: draft` and need a review before promotion. Add `--unique-needles` on a
corpus built with `needle_mode: per_document` so every needle names one report
family (no shared-phrase fallback).

When a generator change rewrites some documents but keeps every document and
passage ID, `retarget` refreshes the target text hashes and moves evidence spans
to the same words, refusing a missing ID or a span whose words disappeared:

```powershell
python -m qrels_drafter retarget `
  --old-corpus <old sdc-s> --corpus bench/corpora/sdc/sdc-s `
  --set bench/qrels/sdc/drafts/sdc-v1
```

Grades and provenance are unchanged, so check first that the judged text still
supports them (for C3, every verified needle phrase has the same holders).

`freeze-split` pairs dev/test over the queries a review kept, so after
rejections (or appended drafts) the stored splits must be recomputed the same
way. `resplit` does that and touches nothing but the `split` fields of
non-rejected queries and `query_counts`; it refuses, without writing, when a
stratum is odd (add or reject one draft first):

```powershell
python -m qrels_drafter resplit --set bench/qrels/sdc/drafts/sdc-v1
```

`apply-review` applies the JSON Lines output of a reviewer to the draft
records it covers (`--corpus`, `--set`, `--review`, `--reviewer`); see
`docs/benchmarks/sdc-v1-second-review.md` for the verdict rules. A model
reviewer's own drafts carry the SHA-256 of the review prompt block.

A passage that gets the grade 0 also leaves the evidence of its file, and the
file record becomes the reviewer's own draft. If the file record is verified,
it is disputed instead and the passage keeps its grade. A log that leaves a
file of grade 2 or 3 with text without evidence is refused, and nothing is
written: change the file grade or the passage grade in the log.

Two reviewers disagree when the second one says `reject`, `fix_query`, or
`needs_adjudication` about a query that another one verified, or gives a
verified record another grade. The record stays as it is,
and `disputed_by` in its provenance names the second reviewer. The summary lists
the queries with such a mark under `open_disagreements`. `trim`, `freeze-split`,
`add-pool`, and `publish` refuse while one is open. A third reviewer closes it
with `apply-review`: `accept` and `fix_grades` leave the marked records
`adjudicated` (`fix_grades` can set the final grade), and `reject` rejects the
query. `fix_query` and `needs_adjudication` of a third reviewer leave it open:
a question as it stands is kept or rejected. A reviewer who drafted a record of
the query, or already gave a verdict on one, cannot be the third: such a verdict
changes nothing.

A desk draft also has `negative_queries.draft.jsonl`, the questions that no
file answers (SPEC-0004 R32): `accept` verifies such a row and `reject` rejects
it, and it takes no judgment. For a set split by family, `--prompt` is by
default the desk question review prompt (the log comes from
`pool_drafter review-questions`).

Version 0.2.0 changes (first `sdc-v1` H6 review):

- `known_item`: a title shared by other documents is disambiguated with the
  anchor's unique in-text reference (`Service Agreement — Delta Cooperative
  (CT-2023-00872)`), so every query names one document family.
- `mixed_semantic_metadata`: grades honor every filter (extension, date range,
  folder); every filter-passing document whose title head matches is a target;
  a filter-violating duplicate is grade 0, a superseded version grade 2, and
  evidence is a body passage. On `sdc-v1` the fixed judge reproduces the
  reviewer's corrected grades for all 84 queries.
- `needle_in_haystack`: with `--unique-needles`, a needle is drafted only from a
  phrase one report family holds (C3, with the generator's per-document
  needles).

## What the committed draft contains

As first drafted: 732 queries, 366 in `dev` and 366 in `test`, assigned by the
SPEC-0004 5.4 stratified procedure over `(category, language_slice,
configuration)`. After the first H6 review it holds 1,055 queries: the review
trail of rejected originals, 168 tool redrafts (C2/C3), and 155 semantic
replacements drafted by `llm:claude-opus-5-5@claude-opus-5-5` under
`docs/benchmarks/query-drafting-brief.md` v1 (C4); `resplit` pairs the 720
kept queries 360 / 360. After the second H6 review (deepseek-flash, then
Opus on deepseek's own regrades) no record is a draft and the set is
`split_frozen`; the published copy is `bench/qrels/sdc/sdc-v1/`. The
first draft was:

| Category | Queries | Drafter |
|---|---:|---|
| `known_item` | 88 | tool |
| `exact_identifier` | 80 | tool |
| `needle_in_haystack` | 80 | tool |
| `mixed_semantic_metadata` | 84 | tool |
| `filename_partial` | 80 | tool |
| `code_search` | 80 | tool (`code_enabled`) |
| `conceptual` | 80 | LLM |
| `exploratory` | 80 | LLM |
| `cross_language` | 80 | LLM (`cross_lingual`) |

Language slices: 196 Portuguese, 356 English, 80 cross-lingual, 76 `other`
(Spanish 26, French 25, German 25), and 24 non-Latin non-regression (`ja-JP`,
`el-GR`). Every query has candidate document judgments
and at least one passage judgment, with evidence passages for grades 2/3 and
explicit grade-0 rows (absence still means unjudged). Pools are empty: no system
has been run, so no pooling has happened.

`needle_in_haystack` is English-only because every long-report document in the
committed `sdc-s` generation is `en-US`; a Portuguese needle query would have no
target. R17 sets no language minimum for that category.

## Tests

```powershell
cd tools\qrels-drafter
python -m unittest discover -s tests -v
```

The hermetic suite drafts the committed `sdc-smoke` corpus with a deterministic
stub model: byte-identical reruns, provenance scope, draft-only state, evidence
and span rules, the anti-copy guard, a socket-denial test, and a cross-check that
`sdc_generator judgments validate --allow-draft` accepts the result. The
committed-draft tests fail loudly if a record stops being an unverified draft.

## Known gaps

- The model is a 1.5B draft writer: its queries and grades are candidates for
  H6, not authority. Expect the reviewer to rewrite some wording.
- Greedy decoding (Qwen2.5) and fixed-seed sampling (Qwen3) are reproducible on
  the same runner build and thread count, not guaranteed across builds. The
  committed files are the artifact of record.
- No pooling, no frozen hashes, no `test` exposure: the manifest stays
  `state: "draft"`, `test_exposure: "unexposed"`.
- Needles on `sdc-s` are single-target only through the per-document needle
  code: the long reports share one paragraph pool, so nearly every needle
  reads `The XT-<code> calibration protocol requires the`. They are valid but
  lexically easy; richer per-report needle wording would need more generator
  content.
