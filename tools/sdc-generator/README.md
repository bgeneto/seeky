# SDC generator (development tooling)

Deterministic generator for the Seeky Desktop Corpus defined by
[SPEC-0004](../../docs/specs/SPEC-0004-sdc-corpus-and-judgments.md). This is
offline dataset-prep tooling: it is never imported by an engine crate, never
ships with the product, and uses only the Python 3.12 standard library.

## Requirements and setup

- Python 3.12 or newer (the development host currently uses CPython 3.15).
- No third-party packages, no build step, no virtualenv required.
- `requirements.lock` records that the runtime dependency set is empty and
  therefore hash-locked by construction.

Run from `tools/sdc-generator/`:

```powershell
python -m unittest discover -s tests -v
```

From the repository root, put the tool on the path:

```powershell
$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator build --help
```

## Commands

```text
python -m sdc_generator fetch --sources <sources> --cache <cache>
python -m sdc_generator build --profile <profile.json> --seed <seed> \
  --sources <sources> --cache <cache> --output <corpus-dir> \
  [--datasets <prepared-datasets>]
python -m sdc_generator verify --output <corpus-dir>
python -m sdc_generator stamp-mtimes --output <corpus-dir>
python -m sdc_generator judgments validate --set <set-dir> \
  --corpus <corpus-dir> [--allow-draft]
python -m sdc_generator judgments draft --questions <file> [--questions <file>] \
  --corpus <corpus-dir> --set-id <id> --output <draft-dir> \
  [--missing-drafted-by llm:<id>@<revision> --missing-prompt-sha256 <hash>]
python -m sdc_generator judgments trim --draft <draft-dir> [--per-kind <n>]
python -m sdc_generator judgments freeze-split --draft <draft-dir> \
  [--corpus <corpus-dir>]
python -m sdc_generator judgments add-pool --draft <draft-dir> \
  --pool <pool-dir> --corpus <corpus-dir>
python -m sdc_generator judgments publish --draft <draft-dir> \
  --output <frozen-dir> [--corpus <corpus-dir>]
```

Only `fetch` may open a network connection. `build`, `verify`, `stamp-mtimes`,
and every `judgments` command read pinned cache objects, committed files, or local draft
data; a missing cache object is `CACHE_MISS`, not a download. A failed build
writes only into a sibling `.<name>.tmp` directory and leaves an existing
corpus untouched; `publish` likewise refuses an existing output directory and
writes atomically.

Successful `build` and `verify` print the corpus SHA-256 (`corpus_hash`);
`publish` prints the SHA-256 of the exact `judgment-set.json` bytes.
`validate` and `freeze-split` print a compact JSON summary. Structural errors
are one JSON object on stderr:

```json
{"code":"SCHEMA_INVALID","file":"sources/x.json","line":12,"field":"sha256","message":"..."}
```

Paths in diagnostics are repository- or cache-relative.

## Corpus data

`bench/corpora/sdc/` owns the manifests, profiles, renderer lock, notices, and
the committed `sdc-smoke` tree. `sdc-s`, `sdc-m`, and `sdc-desk` are generated
on demand and are not committed. A profile with a `desk` part is planned by
`sdc_generator/desk.py`; it reads prepared datasets (`--datasets`, default
`bench/datasets`) and files of a pinned commit of this repository. See [its README](../../bench/corpora/sdc/README.md).

Rendered files carry their declared date: after writing each file the builder
stamps the file's mtime with the row's `metadata.modified_at` (`os.utime`,
whole UTC seconds derived from the seed, so a rebuild is repeatable). The
engine indexes the filesystem mtime for date filters, so a corpus generated
before this behavior (or one whose files were copied without preserving
mtimes) makes every date-windowed query unanswerable. Fixing it changes no file
content and no `corpus_hash`, but it does change `file_key`/`modified_ns`, so
any existing index built from that tree must be rebuilt.

A git checkout, a plain copy, or a `touch` (the old CI smoke-gate pin) loses
those dates. `stamp-mtimes` restores them on an existing tree from its
`corpus.jsonl`, without rebuilding:

```powershell
$env:PYTHONPATH = "tools/sdc-generator"
python -m sdc_generator stamp-mtimes --output bench/corpora/sdc/sdc-smoke
```

It validates every row before touching any file (a missing or unparseable
`modified_at`, or a path outside the tree, is `SCHEMA_INVALID` and changes
nothing), prints a JSON summary (`rows`, `stamped`, `already_declared`,
`missing`), never creates a file, and exits 1 with `IO_ERROR` when a declared
file is missing. Running it twice is a no-op. `seeky-bench index` refuses an
SDC tree whose files do not carry their declared dates (`CORPUS_MTIME_MISMATCH`,
SPEC-0003-R40).

## Judgment sets

Draft and split-frozen sets live below `bench/qrels/sdc/drafts/<set-id>/` and
use the combined `queries.draft.jsonl`, `qrels.draft.documents.jsonl`,
`qrels.draft.passages.jsonl`, and `pools.draft.jsonl` files from SPEC-0004
§4.7. They are never benchmark-eligible:

- `judgments validate --allow-draft` checks schemas, ordering, provenance,
  target hashes against `--corpus`, and pool rows. The flag is refused outside
  a `drafts` directory and is never needed for a frozen set.
- `judgments freeze-split` requires state `draft`, every non-rejected query to
  be verified or adjudicated, no pool rows, and the SPEC-0004 query
  minima. It verifies the stratified assignment from §5.4 and records the exact
  future `dev`/`test` query-file digests in `query_file_sha256`.
- `judgments publish` requires state `split_frozen`, an unchanged query digest,
  complete provenance on every non-rejected record, and complete pool coverage.
  It omits `rejected` records, refuses a nonempty or incompatible test pool
  panel, writes the §4.3 split files atomically, and records `file_sha256`.
  The output directory must not exist.

Draft provenance is `human:<id>`, `llm:<model>@<revision>` with
`llm_prompt_sha256`, or `tool:<id>@<version>` with `tool_config_sha256`. A tool
or LLM draft is candidate data only: it has no authority over a relevance grade,
and `publish` refuses any unverified record. A reviewer in `verified_by` is
`human:<id>` or `llm:<model>@<revision>` (ADR-0026); a model never verifies its
own draft. A tool drafts only
`known_item`, `exact_identifier`, `needle_in_haystack`,
`mixed_semantic_metadata`, `filename_partial`, and `code_search` records, never
a `cross_lingual` slice (SPEC-0004 §4.6).

The minima applied by `freeze-split` and `publish` follow the set named by the
spec: `sdc-smoke-*` sets use the R26 smoke minima (at least five dev queries
per category, no test split); every other set, including a correction with a new
judgment-set ID, uses the full R16/R17 minima. `reviewers.json` is optional in
a draft; when present, recognized reviewer IDs are checked against every human
provenance value. Its only required content is pseudonymous IDs and roles.

### A set split by family (`sdc-desk-v1`)

A set whose manifest has `"split_by": "family"` follows SPEC-0004-R30 to R32:

- every query has a `kind` and an `answer`;
- the split goes by the family of a file (all files with the same bytes), so
  `freeze-split` and `publish` need `--corpus`;
- in place of the minima above, every kind has the same number of questions, at
  least 50, in both splits, each split has at least 200 Portuguese and 200 English
  questions, and no two questions have the same text;
- questions without an answer are in `negative_queries.draft.jsonl`, at least 50
  in each split. The manifest has `negative_query_counts` exactly when the set
  has this file. The split of such a question comes from its ID;
- `disputed_by` in the provenance of a record names a reviewer who disagrees with
  it. `trim`, `freeze-split`, `add-pool`, and `publish` refuse the set until a
  third reviewer has decided.

The order of the work is: draft and review, `trim`, `freeze-split`, pooling,
`add-pool`, `publish`. `freeze-split` refuses every pool row, so until then a question
judges as relevant only files of its own split.

`draft` makes the draft from files of questions: the file of
`seeky-bench desk-questions` for the kinds that a rule makes, and a file of a
model, which names `drafted_by` and `llm_prompt_sha256`, for `conceptual`,
`two_languages`, and `code`. The searches about subjects that no file has are in the
first file: a model writes them once with
[`desk-missing-subjects-brief.md`](../../docs/benchmarks/desk-missing-subjects-brief.md),
`desk-questions --missing` checks them, and `--missing-drafted-by` and
`--missing-prompt-sha256` name their author and the instruction. `draft` leaves
out a question whose targets lie in both splits, and all but one of the questions
with one text. It prints both numbers.
The rules are in SPEC-0004 section 5.4.

`trim` cuts a reviewed `draft` to one number of questions of each kind and
split. It keeps the first accepted ones, ordered by the number at the end of the
ID and then by the ID, so that the reasons of the questions without an answer
take turns. It removes the rest with their judgments and pool rows. Without `--per-kind` the number is the largest one that every
kind has in both splits. A question that nobody has reviewed is not accepted and
is removed, so run `trim` after the review.

`add-pool` adds a reviewed pool to a `split_frozen` draft. `--pool` is a
directory with the `pools.draft.jsonl` of `pool_drafter` and its two qrels
files after the review. It adds the rows of the pool, a `known_target` row for
each target of a `conceptual`, `two_languages`, or `code` question, and the
`verified` or `adjudicated` judgments of the pooled pairs that the draft does
not judge. It changes no judgment of the draft. It refuses the whole pool, and
writes nothing, when a pooled pair has no such judgment, when the review of the
pool rejected a question that the draft has, when the pool is of
another corpus or names a question that the draft does not have or that has no
pool, and when the result would not pass the checks of publication. A second
run adds nothing.

## Determinism rules

- Values derive from `SHA-256("SDC1\0" + seed + "\0" + purpose + "\0" + key)`
  (SPEC-0004 §4.4), never from a wall clock, host, user, or global PRNG.
- No zlib-dependent output: ZIP containers are stored with fixed timestamps and
  Unix permissions; scans are bilevel PNGs whose deflate stream is written as
  stored blocks; JPEG is deliberately not used in v1.
- PDFs use base-14 Helvetica by name, fixed object order, and a seeded `/ID`.
  No current-date fields.
- Timestamps are whole UTC seconds inside the profile's closed interval.
- Every rendered file's filesystem mtime is set to its declared
  `metadata.modified_at` (SPEC-0004-R4, decision log D-0095); `verify` cannot
  check it because a git checkout does not preserve mtimes.
- Output paths are POSIX-relative; no absolute path enters the corpus.

## Renderer coverage and gaps

Implemented and round-tripped through independent readers: DOCX, XLSX, PPTX,
ODT, RTF, HTML, EPUB, EML, MD, TXT, code (`py`, `rs`, `js`, `ts`, `go`, `sql`),
text PDF, image-only scanned PDF, and scanned PNG.

Formats supported by the Phase 0 engine are additionally checked against the
real extractors through a small harness:

```powershell
cargo build --manifest-path tools/sdc-generator/engine-roundtrip/Cargo.toml
# then run the engine round-trip test with PDFium available
python -m unittest tests.test_renderers -v
```

Known gaps for later work packages:

- Query and qrels *data* belong to WP-1.4; these commands validate and publish
  it. `judgments draft` drafts only the set split by family.
- Scanned fixtures use 150 dpi bilevel PNG with deterministic speckle/skew.
  JPEG compression artifacts require a deterministic JPEG encoder and are
  deferred; WP-2.11 can extend the real-scan slice.
- ODT, RTF, EPUB, and EML have no engine extractor until WP-3.4; the independent
  readers in `sdc_generator/readers.py` are the required interim oracle.
- This version uses only committed synthetic templates (MIT). External
  public-domain/CC-BY source sets are supported by the manifest and `fetch`
  code and are exercised with local fixtures, but no external sources are
  pinned in v1; adding them needs maintainer license review (§7 question 4).
- Full `sdc-m` materialization is not generated; its profile and the prefix
  logic are validated at reduced scale.
