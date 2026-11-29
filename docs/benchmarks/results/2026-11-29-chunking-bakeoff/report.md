# 2026-11-29 — chunking: strategy and recipe bake-off, Stage A

| Field | Value |
|---|---|
| Work package / spec | WP-2.10 / SPEC-0008 (R17–R22), SPEC-0003 (metrics) |
| Hypothesis | Structure-aware, anchored chunking with an in-document heading header beats fixed 1,200/200 character windows on retrieval quality per index cost, and token windows are a cheaper proxy for it |
| Gate(s) | Q2 (no slice regression), I3 (indexing throughput), R4 (index footprint); S2 only indirectly (passage count feeds the candidate depth); no budget is claimed at T2 |
| Decision | **Inconclusive on quality; keep the as-built default.** The paired differences are all inside the 95 % CI. The as-built 1,200/200 character window therefore stays the deployed default until [ADR-0033](../../../adr/0033-chunking-recipe-and-context-header.md) (Proposed) is accepted; that ADR recommends the SPEC-0008 structure-aware chunker at 256/32, and the budget-conformance fix it needed is **done** (PR #64) |
| Commit | `acc74b485b46e46ed7dab43e883ee1bd3fd1f7cc` for the `mldr-pt` rows, `b5c6d1c04d12f350673d639bc4743f46c02b0a1b` for the `sdc-smoke` rows (both clean trees, `--require-clean`); the commits between them change the size-measurement example only, never the engine |
| Config hash | `01b45b0f26b459725a468956362c8df7d8c112e3216ad590e3aa61371d480c34` (engine snapshot, corpus, and eval settings; identical for every variant — see the system-id caveat in §3) |
| Hardware tier | **T2** (this workstation), not T1: Intel Core Ultra 7 265KF, 20 logical cores, Windows 11 Pro. No latency or throughput entry is a budget claim |

## 1. Setup

### Corpora

| Corpus | Split | Documents | Queries | Why |
|---|---|---|---:|---|
| `mldr-pt` (pinned public set, prepared offline by `tools/dataset-fetch` from the external cache) | `dev` | 6,569 | 200 (`pt`) | The only prepared corpus with genuinely long documents (avg 33 KB, max 412 KB), i.e. the case chunking exists for |
| `sdc-smoke` (committed) | `dev` | 180 (93 indexed by the deployed path) | 40 `default` | Headings, tables, slides, and per-format structure; its documents are short (avg 1.6 KB), so it tests *structure*, not chunk size |

`mldr-pt` was prepared with `python -m dataset_fetch prepare --dataset mldr-pt`
against `%LOCALAPPDATA%\seeky-dev\datasets`; the prepared fingerprint is
`471e4f47af3cca3559de978c77736ee5ffdbf4ac5618893fb340b97eb96bb7c9`, corpus hash
`4ebb4f421afa897a35b95b6c0390fea20a4d42b2d0fd114684f41ee9b25f87f3`. The `test`
split exists for this dataset and was **not** touched: no `test` query was run,
and none can be reached from this report's commands (`--split dev` only).

### Systems compared

Every row indexes and evaluates the *same* corpus with the *same* engine,
extractor, analyzer, query builder, and ranking; only the chunking plan changes.
The plan is selected with `SEEKY_CHUNK_PROFILE` (unset = the deployed chunker),
which is a development override, like `SEEKY_MODEL_DIR`.

| Id | Plan | Family |
|---|---|---|
| `legacy` | (none) | deployed pipeline: `seeky_extract::chunk_text`, 1,200 characters / 200 overlap |
| `chars-1200-200` | `chars,chars=1200,overlap=200` | the same policy through the new extraction and strategy API (controlled baseline) |
| `token-128-0`, `token-128-32`, `token-256-0`, `token-256-32`, `token-384-0`, `token-384-64`, `token-384-0-header` | `token,target=…,overlap=…` | structure-blind fixed token windows |
| `structure-128-32`, `structure-256-32`, `structure-384-48`, `structure-512-64` | `structure,target=…,overlap=…,min=24` | the SPEC-0008-R17–R22 chunker (anchored, structure-aware) |
| `structure-384-48-nohead` | `structure,….min=24,header=0` | heading-path ablation (embedding input without the header) |

`mldr-pt` ran the nine rows that decide the question (`legacy`,
`chars-1200-200`, `token-128-0`, `token-256-32`, `token-384-64`,
`structure-128-32`, `structure-384-48`, `structure-384-48-nohead`,
`structure-512-64`); `sdc-smoke` ran the full fourteen. A full grid on
`mldr-pt` (217 MB) costs about 4 minutes per row on this host.

### Commands

```powershell
$env:CARGO_TARGET_DIR="<shared target>"
cargo build --release -p seeky-bench
cargo build --release -p seeky-extract --example chunk_sizes
pwsh -File docs/benchmarks/results/2026-11-29-chunking-bakeoff/run-bakeoff.ps1 `
  -Bench "$env:CARGO_TARGET_DIR\release\seeky-bench.exe" -Scratch <scratch outside the worktree>
# per corpus and pair of interest:
seeky-bench compare --baseline <raw/mldr-pt/legacy/results.json> `
  --candidate <raw/mldr-pt/structure-384-48/results.json> ... --output <raw/compare-mldr-pt>
pwsh -File docs/benchmarks/results/2026-11-29-chunking-bakeoff/measure-sizes.ps1
pwsh -File docs/benchmarks/results/2026-11-29-chunking-bakeoff/assemble-matrix.ps1
```

Engine configuration: `tools/seeky-bench/configs/chunk-screen-lexical.json`
(`{"schema_version":1,"name":"chunk-screen-lexical","backend":"cpu","semantic":false}`).
**This is lexical-only (`semantic = false`)**: no embedder, no ORT session, no
model download. Every metric comes from `seeky-eval` through `seeky-bench`; the
scripts compute no metric.

### Tokenizer validation

Real token counts come from the WP-2.6 Stage A finalist tokenizers, read from
`%LOCALAPPDATA%\seeky-dev\wp26\stage-a\models` (never copied into the tree):
`e5-small` (XLM-R/SentencePiece), `granite-97m-r2` (ModernBERT), `bekko-a8m`.
`chunk_sizes` writes a chunk dump over one deterministic stride sample per
corpus (598 of 6,569 `mldr-pt` documents; 138 of 174 `sdc-smoke` files that the
extraction service reads), and `measure-tokens.py` counts tokens for those
chunks against a 512-token model maximum — the smallest maximum among the
WP-2.6 finalists, so the reported overflow is the worst case. The tokenizer is a
measurement instrument only; it never places a boundary (SPEC-0008-R20), and the
`tokenizers` crate is allowed only behind `seeky-infer` in `deny.toml`, which is
why this step runs in Python rather than inside the Rust example.

## 2. Results

### Quality (document-level judgments, depth 100, `dev`)

Every figure below is copied from `raw/<corpus>/<variant>/results.json` by
`assemble-matrix.ps1` ([`stage-a-matrix.md`](stage-a-matrix.md)).

**`mldr-pt`, 200 queries, 6,569 documents (6,564 for every planned row — see §3).**

| Variant | nDCG@10 | MRR@10 | Recall@100 | Success@1 |
|---|---:|---:|---:|---:|
| `legacy` (deployed, 1,200/200 chars) | **0.62791** | **0.53227** | 0.960 | 0.215 |
| `chars-1200-200` | 0.62612 | 0.53014 | 0.965 | 0.215 |
| `structure-384-48` | **0.62966** | **0.53243** | 0.960 | 0.205 |
| `structure-384-48-nohead` | 0.62966 | 0.53243 | 0.960 | 0.205 |
| `structure-128-32` | 0.62526 | 0.53040 | 0.955 | 0.210 |
| `structure-512-64` | 0.62079 | 0.52730 | 0.950 | 0.205 |
| `token-128-0` | 0.61754 | 0.51869 | 0.960 | 0.195 |
| `token-256-32` | 0.62451 | 0.52910 | 0.955 | 0.205 |
| `token-384-64` | 0.61955 | 0.51973 | 0.960 | 0.200 |

**Paired comparisons against the deployed baseline** (`raw/compare-mldr-pt/results.json`,
200 paired queries, bootstrap 95 % CI, Holm-corrected):

| Candidate | Δ nDCG@10 (points) | 95 % CI | p | Δ Recall@100 | Δ Success@1 |
|---|---:|---|---:|---:|---:|
| `chars-1200-200` | −0.18 | [−0.94, +0.57] | 0.66 | +0.50 | 0.00 |
| `structure-384-48` | +0.17 | [−1.22, +1.58] | 0.81 | 0.00 | −1.00 |
| `structure-128-32` | −0.26 | [−1.59, +1.01] | 0.70 | −0.50 | −0.50 |
| `structure-512-64` | −0.71 | [−2.35, +0.88] | 0.40 | −1.00 | −1.00 |
| `token-128-0` | −1.04 | [−3.26, +1.01] | 0.35 | 0.00 | −2.00 |
| `token-256-32` | −0.34 | [−1.80, +0.99] | 0.65 | −0.50 | −1.00 |
| `token-384-64` | −0.84 | [−2.41, +0.60] | 0.28 | 0.00 | −1.50 |

**Every difference is inside its CI and none is significant.** The largest
plausible movement is about ±1.5 nDCG points, which is below the Q2 threshold
(2.0) and far below what would justify replacing a shipped default.

**`sdc-smoke`, 40 queries.** Full table in `stage-a-matrix.md`. These rows are
*not comparable across the extraction boundary*: the deployed row indexes 93
documents and every planned row 74 (§3, finding 8). Within the planned rows the
spread is 0.2447 (`structure-128-32`) to 0.2813 (`token-128-32`) nDCG@10, all
inside overlapping CIs (`raw/compare-sdc-smoke/results.json`), which by itself
is a coverage and small-sample artefact, not a ranking result.

### Index cost

From [`raw/measurements.csv`](raw/measurements.csv) (whole data directory,
SQLite + FTS5, measured after each run):

> **Base note (2026-11-29, after the rebase onto `main`).** The quality rows and
> the chunk counts in this report reproduce byte-for-byte on the current base
> (verified for `mldr-pt` `legacy` and `structure-384-48` and four `sdc-smoke`
> rows: identical `run.trec` hashes). The **index-time column does not**: those
> runs used the pre-scheduler synchronous pipeline, while `main` now indexes
> through the job scheduler, which is slower for a bulk first index on this
> host. Read the column as the pre-scheduler cost of each variant, and do not
> compare it with any run after that landing.

| Corpus / variant | Chunks | Index s | chunks/s | Data bytes | Bytes / 1M passages |
|---|---:|---:|---:|---:|---:|
| `mldr-pt` `legacy` | 213,695 | 39.2 | 5,452 | 653,062,783 | 3.06 GB |
| `mldr-pt` `chars-1200-200` | 212,879 | 70.8 | 3,005 | 650,564,439 | 3.06 GB |
| `mldr-pt` `structure-384-48` | 129,085 | 52.5 | 2,456 | 701,197,375 | 5.43 GB |
| `mldr-pt` `structure-512-64` | 103,662 | 48.1 | 2,156 | 748,318,807 | 7.22 GB |
| `mldr-pt` `structure-128-32` | 295,883 | 70.0 | 4,225 | 714,388,767 | 2.41 GB |
| `mldr-pt` `token-128-0` | 522,064 | 106.4 | 4,907 | 628,231,352 | 1.20 GB |
| `mldr-pt` `token-256-32` | 296,539 | 82.7 | 3,584 | 658,005,983 | 2.22 GB |

- Fewer, longer chunks do **not** shrink the index on this corpus: at 384 the
  data directory is 7 % *larger* than the deployed window's, and at 512 15 %
  larger. The document content view (217 MB of text) plus per-chunk row and
  span overhead dominate, and 48/64-token overlap repeats text. R4 is a
  per-passage figure only at `sdc-m` scale; the extrapolated column is quoted
  because the artifact provides it, not as a budget claim.
- Per *document* the structured path costs 25 % more wall-clock than the
  deployed one (6,569 docs: 39 s versus 52 s at 384; the extraction service does
  more work than the flat text reader). Per *chunk* it is 2.2× slower, which is
  the number that matters only if chunk count is a design goal.
- I3 (30 min for ~100k passages at T1) has wide headroom on this host for every
  variant, but a T2 number is not evidence for a T1 budget.

### Chunk size and real-token overflow

From [`sizes/mldr-pt-tokens.json`](sizes/mldr-pt-tokens.json) (598-document
stride sample; the same chunks as `sizes/mldr-pt.json`). "Over" counts chunks
whose real tokenizer count exceeds 512; percentages are over all chunks of that
row.

| Plan | Chunks | chars p95 | estimated p95 | e5 p95 | e5 over (share) | granite over | bekko over |
|---|---:|---:|---:|---:|---:|---:|---:|

| `legacy` | 18,790 | 1,199 | 375 | 331 | 3 (0.02 %) | 2 | 3 |
| `chars-1200-200` | 18,705 | 1,199 | 375 | 331 | 3 (0.02 %) | 2 | 3 |
| `token-128-0` | 45,875 | 409 | 128 | 116 | 0 | 0 | 0 |
| `token-256-32` | 26,073 | 819 | 256 | 228 | 0 | 1 | 0 |
| `token-384-64` | 18,285 | 1,228 | 384 | 338 | 3 (0.02 %) | 2 | 4 |
| `structure-128-32` | 26,039 | 1,262 | 395 | 315 | 3 (0.01 %) | 3 | 4 |
| `structure-256-32` | 15,434 | 1,982 | 620 | 497 | **482 (3.12 %)** | 360 | 549 |
| `structure-384-48` | 11,365 | 2,735 | 855 | 677 | **3,089 (27.18 %)** | 2,780 | 3,199 |
| `structure-512-64` | 9,129 | 3,356 | 1,049 | 826 | **6,082 (66.62 %)** | 5,551 | 6,122 |

- The structure chunker's real chunk is 1.8× its target at 384 and 2.2× at 256:
  the estimator is conservative, but the *boundary* logic is not. The fill loop
  adds whole sentence units and then reaches for an anchor up to twice the
  target, without the §5.7 step 2 rule that a sentence larger than the budget
  is split at the last whitespace before the budget. On real long documents
  that leaves 27 % of chunks above a 512-token model maximum at the
  SPEC-0008 default 384/48 — i.e. a quarter of the corpus is embedded truncated
  by the manifest rule inside `seeky-infer`, which is exactly the R21 gate.
- The deployed window and every token window stay under 512 for all three
  tokenizers (≤ 0.02 %), because their size is bounded by construction.
- Heading header cost, `sdc-smoke` (77 of 138 documents carry a heading path):
  +1.5 `e5-small` tokens per chunk on average (99.1 → 100.6), p95 unchanged at
  204, no chunk crossing 512. On `mldr-pt` the cost is zero because the corpus
  is plain text without headings. The header's *benefit* cannot appear in a
  lexical run (§3, finding 6).
- Text coverage: **0** uncovered non-whitespace characters on both samples for
  every plan. The as-built chunker's 40-character floor can drop a whole short
  document (unit test `char_window_keeps_a_document_the_as_built_chunker_drops_entirely`),
  but it did not fire on either corpus.

> **Post-fix note (2026-11-29, PR #64).** The table and the bullets above are the
> Stage A artifact, measured against the pre-fix chunker. The budget fix
> (`fix(extract): keep structure chunks inside the token budget`) splits an
> oversized sentence at the last whitespace before the budget, charges the
> heading header to the budget, and bounds anchor reach to boundaries the fill
> reached, so it keeps every chunk and embedding input within the `2 × target`
> ceiling. Re-measured with the same tooling, the share over 512 real tokens is
> **0.00 %** at 256/32 (was 3.12 %) and **0.01–0.05 %** at 384/48 (was 27.18 %);
> chunk counts rise 1.5–1.7× (decision log D-0060). The `2 × target` ceiling is
> a sizing bound on the estimate, not an allowance for truncation. Quality has
> **not** been re-measured post-fix: that is the open follow-up for 256/32 and 384/48.

### Pareto view

Quality is tied, so the frontier is decided by cost: `token-128-0` has the
smallest index (1.20 GB per 1M passages) and `structure-384-48` the fewest
chunks (129k) with the best point estimate (+0.17 nDCG points, not
significant) but the largest index of the four short-listed rows. No candidate
dominates on quality, and the cheapest index (128-token windows) is the family
that is neither anchored nor structure-aware. `stage-a-matrix.md` is the
machine-readable frontline.

## 3. Analysis

1. **Quality cannot decide this bake-off.** Every paired 95 % CI contains zero
   on 200 `mldr-pt` queries, and the point spread is under 1.1 nDCG points.
   Reporting a winner from these numbers would be picking noise.
2. **The structure chunker did not respect its own budget** on long documents
   (finding in §2: 27 % of chunks above 512 real tokens at target 384, 67 % at
   512). SPEC-0008 §5.7 step 2 requires an oversized sentence to be split at
   the last whitespace before the budget and step 2's fill to close at the
   boundary that fits; the as-built loop added whole units and reached for an
   anchor up to `2 × target`. This was a conformance defect of the WP-3.4
   chunker, not a property of structure-aware chunking, and it was invisible to
   the unit tests, which use short synthetic paragraphs. **Fixed in PR #64**:
   the same measurement now reports 0.00 % at 256/32 and 0.01–0.05 % at 384/48
   (§2 post-fix note); the remaining gate is the post-fix quality re-measure.
3. **Anchoring is the qualitative difference the numbers cannot price.** The
   deployed window and all token windows chain each window from the previous
   window's end, so a character inserted early in a document moves every later
   boundary and re-embeds the whole tail. The structure chunker's R19 property
   tests (SPEC-0008) prove that an edit changes at most the chunk containing it
   and the next one, and that an append changes at most the final chunk. For a
   desktop search engine that re-indexes on every save, this is the property
   worth paying a quarter more indexing time for.
4. **Structure also removes boundary classes the windows cannot see.** A
   window can split a table row, a slide body, or a code block; the structure
   chunker never crosses a page, slide, sheet section, or code-block edge
   (`chunk_never_crosses_a_page_or_slide_boundary`), and its heading path makes
   a passage self-describing without the file name.
5. **Fewer chunks is not cheaper here.** At `mldr-pt` scale the 384-token
   structure row has 40 % fewer chunks than the deployed window but a 7 %
   larger data directory, because the content view and per-row overhead
   dominate. Any decision that relied on "bigger chunks save disk" would be
   wrong on this evidence.
6. **The heading header is a dense-space question, and this run is lexical.**
   The store indexes the chunk text; the header exists only in the embedding
   input (SPEC-0008-R18), so `structure-384-48` and `structure-384-48-nohead`
   are identical by construction — and they are, in every column. Only WP-2.6
   Stage B (a deployed embedder) can show the header's retrieval benefit; this
   report bounds its cost (+1.5 tokens) and confirms the privacy property it is
   designed with (the file name never reaches the input, engine test
   `the_file_name_never_reaches_the_embedding_input`).
7. **The deployed window is not anchored and silently drops short tails.** Its
   40-character floor means a document shorter than 40 characters produces no
   chunk at all; the same policy through the strategy API keeps it. This is
   small but is the kind of silent loss R22 exists to prevent.
8. **Coverage, not chunking, explains the `sdc-smoke` gap.** 19 of the 174
   classifiable files in that corpus are non-UTF-8 `.md`/`.txt`/`.html`
   (the generator includes legacy-encoded variants); the deployed extractor
   decoded them lossily, while the SPEC-0008 extractor rejects them as
   `binary content` (`sizes/sdc-smoke-legacy.json` →
   `extraction_failures: {html: 1, md: 9, pdf: 17, txt: 9}`). Every planned row
   therefore covers 74 documents against the deployed row's 93, and the
   `sdc-smoke` cross-row deltas are not a chunking measurement. Fixing encoding
   detection belongs to the extraction lane (WP-3.4/WP-3.7), not here.
9. **Five `mldr-pt` documents fail the structured extraction** (6,569 → 6,564),
   the same class of failure at plain-text scale. The effect on the comparison
   is ≤ 0.08 % of the corpus and is disclosed rather than corrected.
10. **The system id is the same for every row.** `SEEKY_CHUNK_PROFILE` is a
    development override and is not part of the engine config snapshot, so the
    harness recorded one `system_id` (`01b45b0f`) for all nine `mldr-pt` rows
    and the paired report lists them by `candidate_system_ids` order. When the
    chunking recipe becomes a real configuration key, it must enter the
    snapshot (and therefore the chunking key and the generation) or the
    comparison tooling cannot tell two chunkings apart.

### Threats to validity

- **Lexical only.** Chunk size and the heading header act on the dense space
  first; a lexical BM25 over the stored text is a lower bound on their effect.
  The real decision needs WP-2.6 Stage B, and ADR-0033 says so.
- **T2 host, single run per row.** Index times are wall-clock on a developer
  machine with other work in flight; they are compared within this run only.
  The paired quality statistics are deterministic (same index, same queries).
- **Corpus scale.** 200 queries (pt) and 2,172 passages is the `dev` screen, not
  the `sdc-m` confirmation set; `test` was never opened.
- **Chunk-size sample.** 598 of 6,569 documents by stride; the sample is
  deterministic (sorted paths, fixed stride) and the plans share it, so rows
  are comparable even though absolute percentages carry sampling error.

## 4. Decision and follow-ups

- **No default change.** The as-built 1,200/200 character window stays the
  deployed chunker. The brief requires an accepted ADR before the default
  moves, and the quality evidence here is a tie.
- **ADR** ([ADR-0033](../../../adr/0033-chunking-recipe-and-context-header.md),
  accepted (delegated): structure-aware, anchored chunking at `target_tokens = 256`,
  `overlap_tokens = 32`, `min_tokens = 24`, `heading_path_format = 1`. Rationale:
  it is the only family that is anchored and structure-aware, it is
  quality-neutral pre-fix, and the budget fix below is **done**: the truncation
  share is 0.00 % at 256/32 (was 3.12 %) and 0.01–0.05 % at 384/48 (was
  27.18 %). 384/48 is therefore **viable after the quality re-measure**, and it
  is also the best point estimate here; it is not the target until that
  re-measure, and 256/32 is the conservative target until then. The fix's
  `2 × target` ceiling is a sizing bound on the chunk estimate, not a truncation
  allowance.
- **Follow-up (extract, done in PR #64):** an oversized sentence splits at the
  last whitespace before the budget, nothing carries a chunk past the ceiling,
  the heading header is charged to the budget, and anchor reach is bounded to
  boundaries the fill reached, per SPEC-0008 §5.7 step 2
  (`fix(extract): keep structure chunks inside the token budget`, tests for a
  long unpunctuated paragraph, an oversized sentence, CJK, an oversized sheet
  row and code block, the header budget, and a seeded property that no chunk or
  embedding input exceeds the `2 × target` ceiling). Owner: WP-3.4.
- **Follow-up (WP-2.10):** re-run the size measurement and the quality
  comparison for 256/32 and 384/48 post-fix; the ADR's 384/48 viability rests on
  it, and the post-fix chunk counts rise 1.5–1.7× (decision log D-0060).
- **Follow-up (WP-2.6 Stage B):** measure the same plans with the deployed
  embedder — the header ablation is unmeasurable in a lexical run, and dense
  retrieval is where chunk size pays.
- **Follow-up (extraction, WP-3.4/WP-3.7):** encoding detection for cp1252/UTF-16
  text, so the new extractor does not lose documents the flat reader could
  decode.
- **Follow-up (engine config, WP-2.10):** put the chunking profile into the
  engine config snapshot when it stops being a benchmark override, so harness
  rows are distinguishable by system id and the chunking key follows the recipe.

## 5. Reproduction

Raw artifacts are committed exactly as the harness wrote them, beside this
report; the scripts only drive runs and assemble tables.

| Path | What it is |
|---|---|
| `run-bakeoff.ps1` | index + eval every variant per corpus, fresh data directory, `--require-clean` |
| `measure-sizes.ps1` | `chunk_sizes` over both corpora plus `measure-tokens.py` |
| `measure-tokens.py` | real-token statistics from the chunk dump and the WP-2.6 finalist tokenizers |
| `assemble-matrix.ps1` | joins `results.json` with the measured cost into `stage-a-matrix.{csv,md}` |
| `raw/measurements.csv` | per-variant documents, chunks, index ms, chunks/s, data bytes, hashes |
| `raw/<corpus>/<variant>/` | `index.json`, `results.json`, `run.trec`, `summary.md`, `config.snapshot.json`, `environment.json` |
| `raw/compare-<corpus>/` | `seeky-bench compare` output: paired deltas, CIs, p-values |
| `sizes/<corpus>.json` | chunk-size distributions, uncovered characters, extraction failures |
| `sizes/<corpus>-tokens.json` | real-token distributions and overflow per tokenizer |
| `sizes/README.md` | what each field means, and how the sample is drawn |

Steps, from the repository root at `acc74b4` with a clean tree:

1. `cargo build --release -p seeky-bench` and
   `cargo build --release -p seeky-extract --example chunk_sizes` into the shared
   target directory.
2. Prepare `mldr-pt` offline: `python -m dataset_fetch prepare --dataset mldr-pt
   --cache %LOCALAPPDATA%\seeky-dev\datasets` from `tools/dataset-fetch`.
3. Run `run-bakeoff.ps1` with a scratch directory outside the worktree (it
   stages harness output there and copies it in only after the last run, so
   `--require-clean` sees an untouched tree).
4. Run `measure-sizes.ps1`, which runs `chunk_sizes` and then
   `measure-tokens.py` with the development Python environment
   (`%LOCALAPPDATA%\seeky-dev\wp06\venv`); tokenizer files come from
   `%LOCALAPPDATA%\seeky-dev\wp26\stage-a\models`, and the chunk dump stays in
   the scratch directory.
5. Run `seeky-bench compare` per corpus into `raw/compare-<corpus>`, then
   `assemble-matrix.ps1`.
6. `test` split: not run, by rule (tuning on `test` is forbidden, and this
   report makes no confirmation claim).
