# Decision log

- **Status:** operational record (ADR-0029). The maintainer reads this to
  review agent decisions after the fact.

Agents add one entry per decision they make in place of the maintainer
(ADR-0029 decision 2): ambiguities, document conflicts, missed budgets,
scope beyond named crates, bake-off outcomes, plan ┬º13 open decisions, and
delegated acceptances of specs and ADRs. Newest entries go first. Entries are
never edited; to reverse one, add a new entry that names it.

Entry format:

```text
### D-NNNN ΓÇö <short question> (YYYY-MM-DD)
- By: <agent identity>, WP-x.y
- Options: <A>; <B>; ΓÇª
- Chosen: <option>, because <reason citing the binding documents>
- Revert: <what to change to undo it>
- Links: <PR, ADR, spec, report>
```

## Entries

### D-0022 ΓÇö Ceilings are not screened at Stage A on this reference runtime (2026-11-28)
- By: WP-2.6 worker, WP-2.6
- Options: screen `bge-m3` and `qwen3-embedding-0.6b` anyway, screen them on the
  English slice only, or keep them as registry ceilings and skip Stage A.
- Chosen: skip. Methodology ┬º8.2 sizes the screening set to "Γëñ 1 h per
  candidate"; measured at ~1 s/doc (`bge-m3`, 568M fp32) and ~2 s/doc
  (`qwen3-embedding-0.6b`, 0.6B decoder) on this CPU, the Portuguese slice
  needs ~1.8 h and ~3.6 h respectively, before the English slice. Neither can
  ship under P1 in any case, and the 278MΓÇô311M challengers already bound the
  practical range. They stay `ceiling` rows for an offline Stage B bound.
- Revert: run `screen` with a ceiling-only candidate document, or a GPU-free
  T1 with more cores, and add the rows to the matrix.
- Links: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/summary.md` ┬º1.3

### D-0021 ΓÇö Stage A truncation and the arctic reference-runtime deviation (2026-11-28)
- By: WP-2.6 worker, WP-2.6
- Options: run every candidate at its native context (up to 32k tokens), as
  one truncated 512-token input, or chunk long documents into 512-token
  passages. For `snowflake-arctic-embed-m-v2.0`: its in-repo
  `trust_remote_code` module, or transformers' native `gte` implementation.
- Chosen: one 512-token input for every candidate, and the native `gte` path.
  Stage A asks whether a model is worth porting, not what a deployed variant
  costs: identical input keeps the comparison fair, 512 tokens is the passage
  scale the product indexes, and native context would blow past the
  methodology ┬º8.2 one-hour-per-candidate timebox on a CPU reference runtime.
  The in-repo arctic module asserts on xformers, which is not in the pinned
  environment; the native path is the same architecture and adds no
  dependency. Stage B measures the deployed ONNX variant, where context and
  chunking are decided.
- Revert: re-run `screen` with another `MAX_TOKENS` (the cache key changes) or
  add xformers to the tooling environment and restore `trust_remote_code`.
- Links: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/`

### D-0020 ΓÇö Stage 0 exclusions for the embedder bake-off (2026-11-28)
- By: WP-2.6 worker, WP-2.6
- Options: screen every candidates ┬º1 row, or exclude the rows that cannot
  ship under ADR-0022 or have no ONNX path, with a recorded reason.
- Chosen: exclude `gety-embed-v0` (no public weights; Gety artifacts are never
  copied), `google/embeddinggemma-300m` (Gemma Terms, manual gate),
  `google/embeddinggemma-2` (an `apache-2.0` tag over a Gemma-family use
  policy, no LICENSE file: ADR-0022 puts it in "review required", so it is not
  screened, not guessed), `nomic-embed-text-v2-moe` (no published ONNX and a
  remote custom MoE module), the Jina rows (CC-BY-NC), `Qwen3-Embedding-4B/8B`
  (GPU-class), and `snowflake-arctic-embed-l-v2.0` (second ceiling; `bge-m3`
  carries that role). Every exclusion is written into candidates ┬º1 with a
  link and a date.
- Revert: add a row back after a maintainer license review or a successful
  export spike, with a new entry.
- Links: `docs/benchmarks/candidates.md` ┬º1

### D-0019 ΓÇö Stage A dev screening set for the embedder bake-off (2026-11-28)
- By: WP-2.6 worker, WP-2.6
- Options: build a new pinned screening subset (new manifest plus lock), or
  screen the full pinned `dev` split of datasets that already exist in
  `bench/datasets/`.
- Chosen: the full pinned dev split, `mldr-pt` (200 queries, 6,569 Portuguese
  Wikipedia documents) and `beir-scifact` (809 queries, 5,183 English
  abstracts), so the labels, the manifest, and the fingerprint are already
  reviewed and `seeky-bench` resolves them without a new dataset. Spanish,
  French, and German slices are not run: the pinned alternatives
  (`miracl-es` 10.4M passages, `mldr-en` 200k documents, `mmarco-*` 8.8M
  passages) exceed the external workspace and the per-candidate timebox of
  methodology ┬º8.2 on the CPU reference runtime, and no `test` split is
  touched. The gap is recorded in the report, not hidden.
- Revert: pin a dedicated screening subset and re-run; the cache key includes
  the input digest, so nothing is reused across a changed set.
- Links: `docs/benchmarks/results/2026-11-28-embedding-bakeoff/summary.md`

### D-0018 ΓÇö WP-1.2 real smoke evidence and the lexical PDF gap (2026-11-29)
- By: orchestrator, Phase 1
- Question: WP-1.2's last item was a real `eval --corpus sdc-smoke` report; the
  lexical CI config disables PDFium, so the run indexes 93 of 180 documents
  and cannot score the 17 PDFs or the formats outside the allowlist.
- Options: hold WP-1.2 until a lexical-with-extraction mode exists; commit the
  lexical-only report as the WP-1.2 evidence and track the coverage gap.
- Chosen: commit the report (`docs/benchmarks/results/2026-11-29-smoke-eval/`,
  macro nDCG@10 0.267780, byte-identical repeat) and mark WP-1.2 Done. The
  report states the lower bound, and the coverage gap is a gate-design decision
  for WP-1.8/Phase 3, not a reason to delay the harness evidence. No threshold,
  config, or engine behavior changed.
- Revert: keep WP-1.2 In progress and reopen the report if the gate must
  include PDFs before the harness is accepted.
- Links: [report](../benchmarks/results/2026-11-29-smoke-eval/report.md),
  [PR #52](https://github.com/bgeneto/seeky/pull/52),
  [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md)

### D-0017 ΓÇö Delegated acceptance of SPEC-0007 v0.4 and SPEC-0008 v0.3 (2026-11-29)
- By: orchestrator, Phase 3 (acceptance reviewer: `llm:deepseek-flash@2026-11-29`,
  an independent session that did not write or edit either spec)
- Question: do the revised Phase 3 specs meet ADR-0029's acceptance criteria after
  the third review?
- Options: accept with the recorded merge corrections; revise again; send both to
  the maintainer queue.
- Chosen: **accept**, with the status line
  `Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)` on both specs.
  The reviewer verified every requirement and each prior finding, and closed the
  remaining blockers as follows: **Q3b** ΓÇö the SPEC-0006 v0.3 ┬º4.5 amendment
  (`CommitFile`/`CommitEmbeddings` with `jobs_done`) is the only data-commit path
  and its SPEC-0006 changelog row is present (D-0014); **Q12** ΓÇö truncation is a
  `seeky-infer` fact, so neither SPEC-0007 R19 nor SPEC-0008 `ChunkStats` counts
  it (D-0016); **Q13** ΓÇö golden snapshots are versioned baselines under the
  SPEC-0002 v1.2 ┬º5.5 amendment, with SPEC-0006-R23 read as "unchanged within a
  baseline" (D-0015). Non-blocking merge corrections are applied in the
  integration commit (SPEC-0007: in-place `done`ΓåÆ`pending` re-arm,
  `FinishJob { Skipped { Vanished } }` for removals, R9 trigger/count wording,
  R19 "cache-missing"; SPEC-0008: Q2/Q3/Q4 marked resolved,
  `extract.max_failed_records`, the missing R4 test row, R21's estimate wording).
  Implementation stays gated by the plan: no WP starts before their dependencies,
  and no requirement is `Implemented` or `Verified` yet.
  **Addendum for SPEC-0008 (same entry, landed with PR #44).** The reviewer also
  confirmed its Q1–Q4: **Q1** model-independent chunking with the `indexing.md`
  §2.4 correction (D-0016); **Q2** in-process extraction first behind
  `ExtractionService`, a same-binary worker only with WP-3.5 fuzz evidence and an
  ADR; **Q3** PDF page-level partials below `max_failed_page_ratio` and MBOX
  record-level partials below `max_failed_records`, archive containers atomic;
  **Q4** block and locator types in `seeky-core`, the taxonomy in SPEC-0008
  Appendix B, no new `Locator` variant in v1, and the SPEC-0006 §4.2 comment
  update as a follow-up. `extract.max_failed_records` is added to SPEC-0008 §4.5
  by that integration commit.
- Revert: set both spec headers back to `Draft` and the [specs index](../specs/README.md)
  rows accordingly, and re-open the review.
- Links: [PR #43](https://github.com/bgeneto/seeky/pull/43),
  [SPEC-0007 review approval](https://github.com/bgeneto/seeky/pull/43#issuecomment-7251630974),
  [PR #44](https://github.com/bgeneto/seeky/pull/44),
  [SPEC-0008 review approval](https://github.com/bgeneto/seeky/pull/44#issuecomment-7251630993),
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md),
  [SPEC-0008](../specs/SPEC-0008-document-extraction.md)

### D-0016 ΓÇö Model-independent chunking and where truncation is counted (2026-11-29)
- By: spec author (Lane P10 revision), WP-3.4/WP-3.5 under D-0011
- Question: `indexing.md` ┬º2.4 said chunks are budgeted "using the active
  embedding model's tokenizer", which contradicts ADR-0018 (chunking before a
  model exists) and SPEC-0006 ┬º7 Q7 (a tokenizer-dependent key forces a full
  re-chunk when the first model arrives). Separately, SPEC-0007 R19 and SPEC-0008
  R21 counted truncated passages in the pipeline/chunker, but the truncation
  happens inside `TextEmbedder::embed_passages` (SPEC-0005, Implemented) and is
  only visible as a `seeky-infer` span field.
- Options: (A) make chunking tokenizer-dependent and keep the counts in the
  pipeline/chunker; (B) model-independent estimator, truncation stays a
  `seeky-infer` fact, no SPEC-0005 change.
- Chosen: (B). `indexing.md` ┬º2.4 now specifies a versioned, model-independent
  estimator with build-time tokenizer validation; SPEC-0008 R20/R21 own the
  recipe and the estimate, the manifest rule performs truncation inside
  `seeky-infer`, and the truncated fraction is a report gate (WP-3.4 report). The
  per-window/per-file counters are removed from SPEC-0007 R19 and
  `ChunkStats::truncated_passages` from SPEC-0008, so no requirement counts what
  it cannot observe and no SPEC-0005 amendment is needed.
- Revert: restore the tokenizer sentence in `indexing.md` ┬º2.4 and re-add the
  counters, which requires a SPEC-0005 contract for per-call truncation.
- Links: [indexing.md](../architecture/indexing.md) ┬º2.4,
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) R19, Q12,
  [SPEC-0008](../specs/SPEC-0008-document-extraction.md) R20, R21, Q1,
  [ADR-0018](../adr/0018-lexical-first-availability.md)

### D-0015 ΓÇö Golden snapshots are versioned baselines (2026-11-29)
- By: spec author (Lane P10 revision), SPEC-0008 Q13 under D-0011
- Question: SPEC-0002 ┬º5.5 and SPEC-0006-R23 (Accepted, Implemented) require the
  committed golden snapshot to stay unchanged, but the Phase 3 extraction and
  chunking change necessarily changes every passage boundary. A WP note or the
  `sdc-smoke` `--allow-config-change` flag cannot authorize changing a golden an
  Accepted spec requires.
- Options: (A) leave the snapshot frozen and refuse the extraction change;
  (B) make the snapshot a versioned baseline that an authorizing spec may
  re-capture; (C) re-baseline through the smoke-gate mechanism.
- Chosen: (B). SPEC-0002 ┬º5.5 (v1.2, spec version 0.6) now defines a
  `golden_baseline_version`; an Accepted spec that authorizes an extraction,
  chunking, tokenizer, or input-recipe change may re-capture the snapshot in the
  same commit with both snapshots in the diff, the authorizing spec's requirement
  IDs, and a CHANGELOG entry. `golden_lexical`/`golden_hybrid_cpu` still compare
  exactly within a baseline, and SPEC-0006-R23's "committed snapshot unchanged" is
  read as "unchanged within a baseline" (a clarification, no requirement text
  change). (C) stays a separate smoke-gate mechanism. This resolves SPEC-0008
  B1/Q13.
- Revert: remove the ┬º5.5 clause and restore the strict reading; WP-3.4 then
  cannot land its extraction change without a new ADR.
- Links: [SPEC-0002](../specs/SPEC-0002-engine-api.md) ┬º5.5, ┬º8,
  [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) R23,
  [SPEC-0008](../specs/SPEC-0008-document-extraction.md) Q13,
  [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R31

### D-0014 ΓÇö SPEC-0006 ┬º4.5 command list: one atomic commit per data change (2026-11-29)
- By: spec author (Lane P10 revision), SPEC-0007 Q3b under D-0011
- Question: SPEC-0007 needs the file/vector data commit and its job completion in
  one transaction, but SPEC-0006 ┬º4.5 (Accepted, Implemented) lists `UpsertFile`,
  `PutVectors`, and `PutCache` as separate commands and is used by the engine,
  the indexer, and the store tests. A Draft-spec acceptance cannot replace an
  Accepted spec's code block on its own.
- Options: (A) keep the old commands and add the new ones beside them;
  (B) replace them, with the old ones deleted from every caller; (C) keep job
  completion as a separate write.
- Chosen: (B), authorized under D-0011. `CommitFile { file, passages, jobs_done }`
  replaces `UpsertFile`; `CommitEmbeddings { generation, entries, jobs_done }`
  replaces `PutVectors` + `PutCache`; `EmbeddedUnit` folds the old
  `VectorRecord` + `CacheRecord`. The PoC-migration and reindex paths call
  `CommitFile` with empty `jobs_done`. SPEC-0006 is v0.3 with a changelog row; no
  requirement changes (R8/R9/R10/R16/R17 hold), and WP-3.1 must not merge until
  this record exists. (A) would keep two paths to one commit; (C) reintroduces
  the replay window.
- Revert: restore the three commands in SPEC-0006 ┬º4.5 and SPEC-0007 ┬º4.6, and
  keep job completion as a separate `FinishJob`.
- Links: [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) ┬º4.5, ┬º8,
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) ┬º4.6, Q3b,
  [PR #43 second review](https://github.com/bgeneto/seeky/pull/43#issuecomment-7251360854)

### D-0013 ΓÇö WP-1.8 required check deferred to repository policy (2026-11-29)
- By: orchestrator, Phase 1
- Question: make `Smoke gate (WP-1.8)` a required PR check, which needs branch
  protection on `main`. The label exists and the gate has run green on real PRs.
- Options: enable branch protection with the gate required (and a bypass for the
  direct-to-main orchestrator flow); leave the gate optional for now.
- Chosen: leave it optional and keep the item in the maintainer queue. Enabling
  protection changes how every contributor (and this unattended flow) lands
  commits, which is a repository policy decision, not a code change; the gate
  has been green on #43/#44/#47 anyway.
- Revert: enable the required check when the maintainer decides the bypass rule.
- Links: [smoke-gate runbook](../benchmarks/smoke-gate-activation.md),
  [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md)

### D-0012 ΓÇö Third pass for the Phase 5/6 specs (2026-11-29)
- By: orchestrator, Phase 5/6
- Question: the second delegated review withholds SPEC-0012/0013 on two small
  blockers each (the battery energy rule and the R25 input; capability flags
  on results and the CI-publish carve-out). ADR-0029 normally sends a
  twice-rejected item to the maintainer queue.
- Options: park both specs; or, under the user's explicit autonomous mandate
  for this run, authorize the narrow corrections and a third review.
- Chosen: authorize the narrow corrections (R9/┬º5.3 energy rule, R5
  `peak_rss_bytes`, R20 capability-flag removal, R32 CI-publish carve-out)
  and run a third acceptance review. This is not a blanket acceptance.
- Revert: leave both specs Draft and add them to the maintainer queue.
- Links: [PR #45 re-review](https://github.com/bgeneto/seeky/pull/45#issuecomment-7251488886),
  [PR #46 re-review](https://github.com/bgeneto/seeky/pull/46#issuecomment-7251489509),
  [SPEC-0012](../specs/SPEC-0012-execution-providers-and-npu.md),
  [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md)

### D-0011 ΓÇö Third Phase 3 spec pass with delegated cross-spec amendments (2026-11-29)
- By: orchestrator, Phase 3
- Question: the second delegated review still withholds SPEC-0007/0008 on
  cross-spec blockers (SPEC-0006 ┬º4.5 command list, the SPEC-0002 ┬º5.5 golden
  snapshot, the model-independent chunking note, plus two interface details).
  ADR-0029 normally sends a twice-rejected item to the maintainer queue.
- Options: park both specs; or, under the user's explicit autonomous
  mandate for this run, authorize the narrow amendments and a third review.
- Chosen: authorize the narrow amendments (SPEC-0006 ┬º4.5 `CommitFile`/
  `CommitEmbeddings`; SPEC-0002 ┬º5.5 versioned golden snapshots;
  `indexing.md` ┬º2.4 model-independent chunking), have the author resolve
  the remaining interface findings, and run a third acceptance review before
  any Phase 3 implementation starts. This is not a blanket spec acceptance:
  the amendments still require the reviewer's verdict.
- Revert: restore the pre-amendment SPEC-0002/SPEC-0006/indexing text and leave
  WP-3.1/WP-3.4 blocked.
- Links: [PR #43 second review](https://github.com/bgeneto/seeky/pull/43#issuecomment-7251360854),
  [PR #44 second review](https://github.com/bgeneto/seeky/pull/44#issuecomment-7251360853),
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md),
  [SPEC-0008](../specs/SPEC-0008-document-extraction.md)

### D-0010 ΓÇö First review rejects the Phase 3 spec drafts (2026-11-29)
- By: orchestrator, Phase 3
- Question: accept SPEC-0007 v0.2 and SPEC-0008 v0.1 at the delegated review?
- Options: accept with clarifications; revise and re-review; send to the
  maintainer immediately.
- Chosen: revise and re-review. The acceptance reviewer found blocking
  inconsistencies in both drafts (job-key/lane coverage, duplicated
  SPEC-0005 batching, the v1 `IndexProgress` path carve-out, an undeclared
  SPEC-0002 amendment, cache/crash semantics, per-language analyzer ownership,
  OCR requirements in the wrong spec, a false normalization property, the
  golden re-capture, and R3's tier). The author is correcting the drafts;
  no implementation starts until a reviewer accepts them. This is the first
  rejection, so it stays with the author rather than the maintainer queue.
- Revert: accept the drafts as-is only after a reviewer verifies each finding
  is resolved or explicitly deferred.
- Links: [PR #43 comment](https://github.com/bgeneto/seeky/pull/43#issuecomment-7251163657),
  [PR #44 comment](https://github.com/bgeneto/seeky/pull/44#issuecomment-7251163696),
  [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md),
  [SPEC-0008](../specs/SPEC-0008-document-extraction.md)

### D-0009 ΓÇö OCR Stage A retrieval proxy and GPU-tier boundary (2026-11-29)
- By: orchestrator, WP-2.11
- Question: the judged scanned-document slice required for a true retrieval
  delta does not exist yet, the GPU-tier VLMs need page/layout pipelines that
  exceed the Stage A timebox, and the four blank pages cannot resolve a 1 %
  no-text gate.
- Chosen: report retrieval impact as a documented anchored-phrase BM25 proxy
  scored by `seeky-eval`'s nDCG, explicitly not a parity claim; keep the
  GPU-tier VLMs as unmeasured finalists and defer their Stage A to a GPU
  host/WP-3.8; record the O4 blank-page granularity limitation rather than
  claiming a pass; make Windows.Media.Ocr reproducible with the committed
  adapter and `winsdk==1.0.0b10`. No default OCR model and no ADR.
- Revert: recompute retrieval impact on a judged scanned slice in WP-3.8 and
  replace the proxy; add a larger blank/no-text slice before any O4 claim.
- Links: [PR #42](https://github.com/bgeneto/seeky/pull/42),
  candidates ┬º5, methodology ┬º2.5/┬º8.8

### D-0008 ΓÇö Modality contract, residency, and preprocessing semantics (2026-11-29)
- By: orchestrator, WP-2.13
- Question: SPEC-0005 R20ΓÇôR23 and SPEC-0006 R25ΓÇôR30 leave several details
  open: the typed error for a channel/component mismatch, when artifact
  containment is checked, image size caps and resize semantics, and how the
  text-channel invariant is enforced.
- Chosen:
  - `GenerationConflict::ComponentRequired` and `ComponentNotAllowed` for the
    channel/component rules; a text channel requires lexical + filename (and
    a text vector when it embeds), a non-text channel rejects them;
  - structural manifest validation does not stat artifacts; containment is
    checked at load before opening the selected component, satisfying R2 while
    keeping R22 provable (the text load never touches vision files);
  - image input is capped at 16 MP / 64 MiB with `ImageReader::limits`;
    `shortest_edge`/`longest_edge` resize center crop-or-pad, `letterbox`
    zero-pads, and `token_budget` is carried for the eventual visual model but
    not applied now;
  - the test-only counting backend proves text queries open no image instance.
- Revert: change the error shape, caps, or resize rule in the manifest/preprocessing
  implementation; no ADR is required, but a spec amendment is needed if the
  observable contract changes.
- Links: [PR #40](https://github.com/bgeneto/seeky/pull/40),
  [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R20ΓÇôR23,
  [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md)
  R25ΓÇôR30, [ADR-0023](../adr/0023-multimodal-ready-engine.md)

### D-0007 ΓÇö Retrieval seam placement and filename scores in WP-2.5 (2026-11-29)
- By: orchestrator, WP-2.5
- Question: R20 requires `seeky-search` to retrieve only through core types and
  to drop its `seeky-store` dependency. `FileSet`, `ChunkContext`, and
  `Hydration` were store types; the filename channel was rank-only.
- Options: (A) keep the types in `seeky-store` and let search depend on it;
  (B) move the shared seam to `seeky-core`; (C) duplicate the types.
- Chosen: (B). `FileSet`, `ChunkContext`, and `Hydration` are retrieval
  vocabulary, not storage implementation; hydration happens after first-stage
  retrieval and does not reintroduce a store dependency. The filename trait
  emits strictly decreasing positional scores because the as-built channel
  only contributes ranks and the trait requires finite higher-is-better
  scores; lexical scores negate `bm25()`. Migration parity compares at f32,
  the trait's score type, which is stricter than the old f64 tolerance.
- Revert: move the seam back to `seeky-store` only with an R20 amendment, or
  give the filename backend a calibrated score.
- Links: [PR #39](https://github.com/bgeneto/seeky/pull/39),
  [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md)
  R20/R21/R23

### D-0006 ΓÇö Smoke-gate checkout-name artifact in filename matching (2026-11-28)
- By: orchestrator, WP-2.4
- Question: the WP-1.8 smoke gate's filename channel matches the absolute
  path, so the baseline checkout name (`baseline` in CI, `...-base` locally)
  contains substrings such as `as` that many Portuguese queries hit. On
  `f707868` this leaves a ~0.04-point residual (well inside the 1.0 gate) that
  depends on the checkout directory name, not on ranking code.
- Options: (A) make the filename match root-independent now (relative
  path/title only); (B) make the gate's checkout names neutral; (C) accept
  the residual and schedule a follow-up.
- Chosen: (C) for WP-2.4. The gate passes at 0.04 and the pre-fix regression
  was 1.95; changing the filename index belongs to WP-2.8 (the filename index
  bake-off), and changing the gate workflow belongs to WP-1.8. Record the
  follow-up rather than widening the threshold or hiding the check.
- Revert: change `filename_filtered` to match only the root-relative path and
  title, or normalize the gate's baseline/candidate checkout names.
- Links: [PR #37](https://github.com/bgeneto/seeky/pull/37),
  [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md)
  R23, SPEC-0003 R29

### D-0005 ΓÇö Bake-off Stage B/C semantics (2026-11-28)
- By: orchestrator, WP-2.2
- Options: (A) one declared system per `--stage confirm` invocation, as
  `seeky-bench eval` does; (B) loop all declared systems inside one
  confirmation. Pareto: (A) quality ├ù total bytes with latency and memory in
  the cost table and budget checks; (B) a multi-axis frontier. Latency:
  nearest-rank p95 with the sample-minimum eligibility rule, or report no
  budget claim.
- Chosen: A/A/nearest-rank. SPEC-0003-R21 governs the one-time `test`
  exposure, and one system per run keeps the ledger auditable; deployment
  cost is measured in bytes, with latency and RSS as checked columns; a run
  below the methodology ┬º3.2 sample minimum is explicitly
  `qualifies_for_budget: false` rather than a budget claim. Stage B scores
  document runs and leaves passage mapping to `eval`, matching its output.
- Revert: add an internal multi-system loop, a multi-axis Pareto, or a
  different percentile estimator before the first confirmation run.
- Links: [PR #36](https://github.com/bgeneto/seeky/pull/36),
  [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R30,
  methodology ┬º8.5

### D-0004 ΓÇö Native OpenVINO and the test-only Gety fixture in WP-2.1 (2026-11-28)
- By: orchestrator, WP-2.1
- Options for the PoC native OpenVINO path: (A) keep it behind the
  off-by-default `legacy-openvino` feature as SPEC-0005 Q2 chose; (B) delete
  it and let WP-5.2 re-add a clean wrapper if its bake-off needs native IR;
  (C) keep it in the default build.
- Chosen: (B). R6 and ┬º6.3 require zero `unsafe`, zero `set_var`/`remove_var`,
  and no `PATH` mutation in `seeky-infer`; the PoC path cannot load the NPU
  library by explicit path without those, and ADR-0019 decision 5 already
  removes native OpenVINO unless WP-5.2 proves an advantage. CUDA and every
  production Gety discovery function are deleted with it. A test-only
  `#[cfg(any(test, feature = "hw-tests"))]` fixture may locate the local
  `gety-embed-v0` artifact to keep SPEC-0002 `golden_hybrid_cpu` green; the
  P8/production inspection rule applies to production paths, not that gated
  fixture. The fixture is unique per process, marker-validated, and never
  distributed; its SPDX value is an explicit test-only placeholder.
- Revert: restore the PoC path behind `legacy-openvino` with explicit-path
  loading and zero `PATH` mutation, or drop the native comparison in WP-5.2;
  move the fixture discovery to an env-only helper if the inspection must
  cover test code too.
- Links: [PR #35](https://github.com/bgeneto/seeky/pull/35),
  [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R6/R19,
  audit A9

### D-0003 ΓÇö Bake-off Stage A dataset interchange and manifest provider metadata (2026-11-28)
- By: orchestrator, WP-2.2
- Options for the Stage A input: (A) keep the BEIR-layout dev set as the
  interchange and add the SDC dev export in the benchmark lane; (B) add an
  SDC reader to `tools/model-export` now; (C) defer Stage A entirely.
- Chosen: (A). SPEC-0005-R29 requires the frozen `dev` screening set and
  metrics computed only through `seeky-bench`/`seeky-eval`; the BEIR layout
  is the existing interchange (SPEC-0003 ┬º4.2), and the SDC-specific export
  belongs to the benchmark lane before the first SDC screen in WP-2.6.
  `emit-manifest` writes `providers: ["cpu"]` and `ep_hints: null` until a
  validated accelerator variant exists; the bake-off lane supplies that
  metadata then (SPEC-0005 ┬º4.1). `default_channel` is `text` when any text
  component exists, matching the unified multimodal channel of SPEC-0006
  ┬º5.4.
- Revert: add a shared SDC reader to `tools/model-export` and change the
  manifest defaults before the first SDC Stage A run.
- Links: [PR #34](https://github.com/bgeneto/seeky/pull/34),
  [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R28/R29

### D-0002 ΓÇö Phase 2 wave 1 lanes and ordering (2026-11-28)
- By: orchestrator, Phase 2
- Options: run WP-2.1, WP-2.2, WP-2.4, and WP-2.13 at once; run WP-2.1 and
  WP-2.4 together with a shared-file handoff; sequence WP-2.4 after WP-2.1
  and start only WP-2.2's schema-only stages beside it.
- Chosen: WP-2.1 (lane P1) and the offline `tools/model-export` stages of
  WP-2.2 (lane P3) run now; WP-2.4 (lane P2) starts after WP-2.1 because both
  own `crates/seeky-core/src/lib.rs`, `crates/seeky-engine/src/engine.rs`, and
  `crates/seeky-search/src/search.rs` (AGENTS ┬º4 parallel rule 2); WP-2.13
  (lane P4) starts after WP-2.1 and WP-2.4, as the plan says. WP-2.2's R28
  cross-language test and R30 deploy/confirm stages wait for WP-2.1, and its
  R24ΓÇôR29 Python toolchain depends only on the Accepted SPEC-0005 ┬º4.1 schema.
- Revert: stop the lanes, restore their branches, and re-plan the wave in
  `agent-briefs.md` ┬º7.
- Links: [`agent-briefs.md`](agent-briefs.md) ┬º7, plan ┬º16 item 7,
  [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md),
  [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md)

### D-0001 ΓÇö Adopt autonomous agent operation (2026-11-28)
- By: maintainer, with `llm:claude-opus-5-5@claude-opus-5-5`
- Options: keep every human gate; delegate gates to reviewer agents and keep
  a short list of hard stops; remove every gate.
- Chosen: delegate (ADR-0029), so agents build the software unattended.
- Revert: supersede ADR-0029 and restore the stop list in `AGENTS.md` ┬º4.
- Links: [ADR-0029](../adr/0029-autonomous-agent-operation.md)
