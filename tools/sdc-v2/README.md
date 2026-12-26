# sdc-v2 assembler (development tooling)

Builds the draft `sdc-v2` judgment set from the published `sdc-v1` set plus a
**review-applied** `sdc-v2` depth-20 pool, then validates it with the published
`sdc-generator` commands. It is the assembly step of SPEC-0004 §5.6 / R24:

1. everything `sdc-v1` verified is carried over (dev and test queries, every
   document and passage judgment);
2. only `verified`/`adjudicated` pool judgments are added — a `draft` or
   `rejected` pool row is never promoted, and no grade is invented for a pair
   that has none;
3. every pooled pair left without a verified judgment is **disclosed** by
   count (never graded);
4. corrupt inputs are refused with a typed, location-bearing error.

`prepare-review` closes the other half of the loop: `pool-drafter` writes a pool
but not the state-`draft` *set* that `qrels-drafter apply-review` requires, so
this tool builds that working set too. Full pipeline:

```text
pool-drafter ──► sdc_v2 prepare-review ──► sdc_v2 filter-review
             ──► qrels_drafter apply-review ──► sdc_v2 assemble
             ──► sdc_v2 check ──► sdc_generator publish
```

`filter-review` implements D-0116/D-0118: a reviewer sees only pooled
documents, so a `reject` verdict ("the query is unanswerable") cannot be
justified from that evidence and must not remove a query. It writes the log
minus the dropped verdicts (byte for byte, default `reject`), keeps the dropped
rows in a separate log, and reports the per-verdict counts. Apply the kept log
with `qrels_drafter apply-review` - never the dropped one - and pass the dropped
log to `pool_drafter adjudicate --rejects`, which turns each reject into a
grade-0 dispute per positive pooled pair so the third family decides it and
every pooled pair still gets an explicit grade before publication.

Standard library only, offline, never imported by an engine crate, never ships.

## Commands

Run from the repository root. `PYTHONPATH=tools/sdc-v2` (the other SDC tools
work the same way); no build step and no dependency to install.

```powershell
$env:PYTHONPATH = "tools/sdc-v2"

# 0. Build the working set apply-review needs (see the next section).
python -m sdc_v2 prepare-review `
  --v1 bench/qrels/sdc/sdc-v1 `
  --pool bench/qrels/sdc/pool-drafts/sdc-v2/dev `
  --output bench/qrels/sdc/drafts/sdc-v2-review `
  --corpus <sdc-s tree> --review bench/qrels/sdc/reviews/<log>.jsonl `
  --reviewer llm:<model-id>@<immutable-revision>

# 1. Drop review verdicts the pooled evidence cannot justify (D-0116/D-0118).
python -m sdc_v2 filter-review `
  --review bench/qrels/sdc/reviews/<log>.jsonl `
  --output bench/qrels/sdc/drafts/<log>-filtered.jsonl `
  --rejects bench/qrels/sdc/drafts/<log>-rejects.jsonl `
  --report bench/qrels/sdc/drafts/<log>-filter.json

# 2. Assemble the draft set (SPEC-0004 4.7 draft layout, quarantined).
python -m sdc_v2 assemble `
  --v1 bench/qrels/sdc/sdc-v1 `
  --pool bench/qrels/sdc/drafts/sdc-v2-review `
  --output bench/qrels/sdc/drafts/sdc-v2 `
  --corpus <sdc-s tree> `
  --report <out>/sdc-v2-assembly-report.json

# 3. Validate it and read the gates (read-only; runs the generator validator).
python -m sdc_v2 check `
  --set bench/qrels/sdc/drafts/sdc-v2 `
  --corpus <sdc-s tree>
```

`--pool` must be the **review-applied** directory (`qrels.draft.documents.jsonl`
already rewritten by `qrels-drafter apply-review`), not a fresh
`pool-drafter` output: a fresh pool is `state: draft` throughout and would
therefore add nothing. That is exactly what `prepare-review` produces for
`apply-review` to rewrite in place.

`assemble` writes only `judgment-set.json`, `queries.draft.jsonl`,
`qrels.draft.documents.jsonl`, `qrels.draft.passages.jsonl`, and
`pools.draft.jsonl`. It refuses an existing output unless `--force`, and
`--force` never deletes a file it does not own.

## Preparing the review working set (`prepare-review`)

`qrels-drafter apply-review` needs a **draft set**: `judgment-set.json`
(`state: draft`, a compatible corpus hash), `queries.draft.jsonl`,
`qrels.draft.documents.jsonl`, `qrels.draft.passages.jsonl`, and
`pools.draft.jsonl`. `pool-drafter` writes only the last three, so nothing can
be reviewed without this step.

```powershell
python -m sdc_v2 prepare-review `
  --v1 bench/qrels/sdc/sdc-v1 `
  --pool bench/qrels/sdc/pool-drafts/sdc-v2/dev `
  --output bench/qrels/sdc/drafts/sdc-v2-review `
  [--corpus <sdc-s tree>] [--review <log>] [--reviewer llm:<model>@<revision>] `
  [--dry-run] [--json]
```

It writes:

| File | Content |
|---|---|
| `judgment-set.json` | `judgment_set_id: sdc-v2`, `state: draft`, `supersedes: sdc-v1`, `sdc-v1`'s `compatible_corpus_hashes` and `split_seed`, `test_pool_system_ids` = `sdc-v1`'s panel, empty `query_file_sha256`/`file_sha256` |
| `queries.draft.jsonl` | the `sdc-v1` queries of the pooled split, presented as `state: draft` with `verified_by: []`; each row keeps its original `drafted_by` and `llm_prompt_sha256`/`tool_config_sha256` |
| `qrels.draft.documents.jsonl`, `qrels.draft.passages.jsonl`, `pools.draft.jsonl` | the pool's files **copied byte for byte**: every judgment stays `state: draft`, no grade is touched or invented |

Why the queries are drafts: `apply-review` promotes only records that are still
`state: draft`, and its `reject` verdict requires a draft query. Presenting the
queries as drafts is what makes the log applicable; it does **not** un-verify
`sdc-v1` (the published set is untouched, and `assemble` re-carries `sdc-v1`'s
own rows).

The tool refuses a pool that already carries a `verified`/`adjudicated` row
(the review already ran — use `assemble` on it), a pool row from the other
split, a pool system outside `sdc-v1`'s panel plus `--dense-only-system`, an
existing output without `--force`, and an output outside the
`bench/qrels/sdc/drafts/` quarantine.

It prints the exact next command and does not run it:

```text
sdc-v2 working set (draft): 360 dev / 0 test queries, 5,242 document and 6,110
passage pool judgments (11,352 draft), 7,200 pool rows
  set: bench/qrels/sdc/drafts/sdc-v2-review
  supersedes: sdc-v1 -- corpus hash 3dbc2e22...
next (not run):
  python -m qrels_drafter apply-review --corpus <sdc-s tree> --set bench/qrels/sdc/drafts/sdc-v2-review --review <review log> --reviewer llm:<model-id>@<immutable-revision>
```

`--dry-run` performs every check and writes nothing.


### Dry run and inspection artifacts

```powershell
# Check every input and print the counts; write nothing.
python -m sdc_v2 assemble ... --dry-run

# Also write the split-named files (pools.dev.jsonl, an empty pools.test.jsonl,
# queries.<split>.jsonl, qrels.<split>.*) for human inspection. NOT a published
# set: no file_sha256 is frozen and `judgments validate --allow-draft` does not
# read this layout.
python -m sdc_v2 assemble ... --published-preview <dir>
```

### Publication path

The generator's `freeze-split` **refuses a draft that already carries pool
rows** ("split freeze must precede run pooling"). `sdc-v2` inherits `sdc-v1`'s
frozen query membership and adds pools, so assemble it directly as a
split-frozen draft; the tool recomputes the per-split query digests and refuses
unless they equal `sdc-v1`'s recorded hashes:

```powershell
python -m sdc_v2 assemble ... --state split_frozen
python -m sdc_v2 check --set bench/qrels/sdc/drafts/sdc-v2 --corpus <sdc-s tree>
# then, by a human, in this order (printed by `check`, never run by it):
#   python -m sdc_generator judgments publish --draft bench/qrels/sdc/drafts/sdc-v2 --output bench/qrels/sdc/sdc-v2
#   python -m sdc_generator judgments validate --set bench/qrels/sdc/sdc-v2 --corpus <sdc-s tree>
```

`check` prints that sequence with the right paths and notes; it is read-only by
design — it never freezes, publishes, or edits a set.

## What `check` reports

`check` runs `sdc_generator judgments validate --set <set> --corpus <tree>
--allow-draft` (subprocess, `PYTHONPATH` pointed at `tools/sdc-generator`,
`--sdc-generator` to override) and then names the SPEC-0004 §6.1 tests it can
exercise from the assembled rows:

| Test | What this tool checks |
|---|---|
| `pool_is_depth_20_union_of_all_systems` | every run row is rank 1..=20 from a declared system; rows and systems are counted. The union itself is the drafter's (`pool-drafter` keeps the top 20 of each run). |
| `known_targets_and_manual_candidates_are_pooled` | `origin: known_target`/`manual` rows are accepted and judged like run rows; counts are reported. |
| `frozen_pool_has_no_unjudged_candidate` | `open` while pooled pairs lack a verified judgment, `fail` in a frozen set — the gate publication must close. |
| `test_pool_panel_precedes_exposure` | `test_pool_system_ids` is nonempty while `test_exposure` is `unexposed`. |
| `unverified_item_never_enters_test` | no test-split judgment is `draft` or `rejected`. |
| `provenance_is_complete_for_human_llm_and_tool_drafts` | every row carries `drafted_by`, `verified_by`, `state`; an LLM draft keeps `llm_prompt_sha256`; a tool draft keeps `tool_config_sha256`. |
| `explicit_zero_is_distinct_from_unjudged` | grade 0 is a written judgment; absent rows stay unjudged and are counted separately. |

Exit codes: `assemble` 0 written (or dry run clean), 2 error. `check` 0 ready,
1 not ready (a failing gate or a failing validation). Errors print one JSON
object on stderr (`{"code","file","line","field","message"}`).

## Header fields `assemble` writes

| Field | Value |
|---|---|
| `judgment_set_id` | `--set-id` (default `sdc-v2`) |
| `state` | `draft` (default) or `split_frozen` (`--state`) |
| `supersedes` | the `--v1` set id (`sdc-v1`) |
| `split_seed`, `compatible_corpus_hashes`, `query_counts` | carried from `sdc-v1` (query membership is immutable) |
| `query_file_sha256` | `{}` for `draft`; `sdc-v1`'s values for `split_frozen` after recomputation |
| `file_sha256` | `{}` (nothing is published yet) |
| `test_pool_system_ids` | `sdc-v1`'s panel plus `b0-dense-only` **when the pool uses it** (D-0104) |
| `test_exposure` | `unexposed` |

Every carried row keeps its `drafted_by`, `verified_by`, `adjudicated_by`,
`llm_prompt_sha256`/`tool_config_sha256`, grade, evidence, and target hashes;
only `judgment_set_id` changes, because a new set id is a new version.

## Inputs it refuses

- a `--v1` set that is not `state: frozen`, or whose files do not match its
  `file_sha256` (corrupt or edited input);
- duplicate query ids, duplicate `(query, document)` judgments, duplicate
  `(query, document, passage)` judgments, duplicate pool rows;
- a pool judgment for a pair `sdc-v1` already judged (a pool adds new pairs);
- a pool row whose `system_id` is outside `sdc-v1`'s panel plus
  `--dense-only-system` (default `b0-dense-only`);
- a pool row for the other split, or for a query the set does not carry;
- a verified/adjudicated document judgment whose evidence passage has no
  verified positive passage judgment of its own;
- a `draft-summary.json` that claims `complete: true` while a pooled pair has no
  judgment row at all;
- a pool drafted for another `judgment_set_id` or another split;
- an output path outside a `bench/qrels/sdc/drafts/` quarantine, or an existing
  output without `--force`.

## Tests

```powershell
python -m unittest discover -s tools/sdc-v2/tests
```

Hermetic: a synthetic four-document corpus, a synthetic `sdc-v1` (two dev
queries, one test query), a pool in every review state, and a fresh
`pool-drafter`-shaped pool, all in a temporary directory. No network, no
committed corpus text, no model call.

Besides the assembler and gate tests, three tests run the real tooling:

- `test_apply_review_accepts_the_prepared_working_set` runs
  `qrels_drafter.review.apply_review` over a `prepare-review` output and a
  synthetic prompt-v1 log (one `accept`, one `fix_grades`), and asserts the
  accepted rows are `verified` while a changed grade becomes the reviewer's own
  draft;
- `test_the_reviewed_set_validates_with_the_generator` runs
  `sdc_generator judgments validate --allow-draft` over that reviewed set;
- `test_the_reviewed_working_set_feeds_assemble` assembles it, checks that the
  reviewer's own draft is excluded and disclosed, and that `check` exits 0.

The canonical JSONL encoder is also pinned byte for byte against the
generator's.

## Known schema gaps (reported, not worked around)

1. §4.7 fixes the draft filenames (`queries.draft.jsonl`,
   `pools.draft.jsonl`, …) and the validator rejects any other entry in a draft
   directory, so the assembled set cannot literally be `pools.dev.jsonl` +
   `pools.test.jsonl` while `state: draft`. Those split-named files are written
   by `--published-preview` for inspection only.
2. `judgments freeze-split` refuses a draft with pool rows, so the v2 delta
   cannot pass through it: `--state split_frozen` inherits and re-verifies
   `sdc-v1`'s frozen query hashes instead.
3. The schema has no field for "pooled but unjudged"; the disclosure is printed
   and written to the `--report` JSON, not into `judgment-set.json`.
