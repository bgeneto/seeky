# Structured source-code extraction and semantic distillation

- **Status:** done
- **Owner:** agent
- **Approved:** maintainer, 2026-12-06
- **Updated:** 2026-12-06
- **Branch:** plan/code-extraction-and-semantic-distillation
- **Records:** ADR-0075 (code semantic distillation policy); SPEC-0008 v0.17 (Appendix A extension expansion, Appendix B `CodeText` block kinds, R31 implemented); mini-evaluation report [`2026-12-06-code-semantic-distillation`](../../benchmarks/results/2026-12-06-code-semantic-distillation/report.md)

## Current state

- **Next:** none; the plan is complete. The hybrid semantic-quality arm needs a local model and is queued in [`../maintainer-queue.md`](../maintainer-queue.md).
- **Work in progress:** none
- **Verify before continuing:** `cargo test -p seeky-engine --test code_semantic_distillation`, `python tools/spec-tests/spec_tests.py --check`, `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:** Wave 4 (`S4.1`, `S4.2`) is committed. The hardware-free A/B is 48.9 % fewer vectors and 88.5 % fewer embedding-input characters on `code-semantic-distill`; lexical-only nDCG@10 is 0.7737 / MRR@10 0.7742. The hybrid run stays in the maintainer queue.

## Context and goal

Seeky already supports 45 source-code extensions as opt-in `FileClass::Code` (`DocumentFormat::CodeText`) under [ADR-0024](../../adr/0024-source-code-indexing-opt-in.md) and [SPEC-0008](../../specs/SPEC-0008-document-extraction.md) Appendix A. However, two gaps limit usefulness and efficiency for users who enable `index.code_indexing`:

1. **Flat extraction:** In `crates/seeky-extract/src/formats/text.rs` (`build_plain`, lines 122–153), `DocumentFormat::CodeText` emits every non-empty line as `BlockKind::Code`. It does not distinguish comments/docstrings (`BlockKind::Paragraph`, already named in SPEC-0008 Appendix B) or top-level declarations (`BlockKind::Heading`), so structure-aware chunking and `heading_path` carry no code structure.
2. **Wasteful, noisy embeddings for code:** In `crates/seeky-engine/src/indexing/lanes.rs` (lines 782–785, 1118), every passage of a `Code` file is embedded verbatim. General-purpose multilingual text embedders (`bekko`, `e5`) produce low-signal vectors on raw syntax boilerplate (`for` loops, imports, braces), while spending CPU time and vector-index bytes (P1, P4). Meanwhile, a desktop file finder searching code by meaning relies primarily on comments, docstrings, and declaration signatures (function/class/struct/module/subroutine names), while exact identifiers, constants, and error strings belong in lexical search (FTS5).
3. **Missing common extensions:** Several widely used programming/scripting/IDL extensions that fit cleanly into the same lightweight lexical families (e.g., `f08`, `f18`, `zig`, `nim`, `ex`, `exs`, `erl`, `hrl`, `hs`, `ada`, `vhd`, `vhdl`, `pas`, `clj`, `fish`, `awk`, `cmake`, `tf`, `hcl`, `nix`, `proto`, `graphql`, `cu`, `v`, `sv`, `glsl`, `hlsl`, `wgsl`, etc.) are not yet in Appendix A.

**Goal:**
- Expand opt-in `FileClass::Code` coverage in SPEC-0008 Appendix A with common languages that fit five lightweight, zero-dependency lexical families.
- Implement structured code extraction in `seeky-extract` (Idea A): preserve 100% of source text and `Locator::Line` offsets (keeping FTS5 lexical search, snippets, and preview intact), while classifying comments/docstrings as `BlockKind::Paragraph`, declarations as `BlockKind::Heading { level }`, and bodies as `BlockKind::Code`.
- Implement a dedicated semantic distillation policy for `FileClass::Code` (Idea B): embed only semantically informative code passages using distilled input (heading path + comments/docstrings + declarations with `camelCase`/`snake_case` identifier splitting, never filename/path), skipping pure-body boilerplate passages from the vector index with a safe fallback for short uncommented scripts.
- Prove the CPU/vector-count savings and retrieval quality impact with a reproducible `code_enabled` mini-evaluation report (P7).

## Scope and non-scope

- **In scope:**
  - ADR-0075 specifying the code semantic distillation policy and fallback rule.
  - SPEC-0008 amendment (v0.16): expanded `Code` extensions in Appendix A, updated `CodeText` block kinds in Appendix B, and a new requirement (`SPEC-0008-R31`) for code semantic distillation.
  - Lightweight 5-family lexical code extractor in `seeky-extract` (pure Rust, zero new crates) with fuzz coverage.
  - Deterministic code semantic distiller + identifier splitter in `seeky-extract`, wired into `seeky-engine`'s semantic lane for `FileClass::Code` only, with clean semantic-coverage accounting and zero SQLite schema migration.
  - Synthetic multilingual (en/pt) `code_enabled` mini-evaluation corpus, queries, qrels, and benchmark report comparing baseline verbatim code embedding vs. distilled code embedding (vector count, embed latency, nDCG@10 / MRR@10).
- **Not in scope:**
  - Adding `tree-sitter` or per-language AST grammar dependencies (binary size, license audit per grammar, and maintenance cost are out of proportion for opt-in file search).
  - Changing `index.code_indexing` default (stays off by default per ADR-0024).
  - Changing `FileClass::Document` extraction, chunking (`poc-v1` per ADR-0069), lexical indexing, or embeddings.
  - Opening source files directly with OS handlers (stays forbidden per ADR-0024).
  - Adding generated/minified/secret files (`.env`, `.min.js`, lockfiles) or ambiguous `.m` without explicit disambiguation.

## Approach and rejected alternatives

### Design

1. **Five lexical families (zero new dependencies, pure Rust in `seeky-extract::formats::code`):**
   - **C-like** (`//`, `/* */`, `{}`): `c h cpp hpp cc cxx hh hxx cs java kt go rs js jsx mjs cjs ts tsx php swift scala dart cu cuh zig groovy proto v sv glsl hlsl wgsl mm` (plus `.m` when first-line heuristic detects Objective-C)
   - **Hash / Script** (`#`, `"""`/`'''` docstrings): `py pyw rb pl r jl sh bash zsh fish ksh awk ps1 psm1 psd1 ex exs nim cr cmake mk tf hcl nix graphql gql tcl`
   - **Fortran** (`!`, fixed-form col. 1 `C`/`c`/`*` for `f`/`for`/`f77`; `PROGRAM`/`MODULE`/`SUBROUTINE`/`FUNCTION`/`TYPE`): `f for f77 f90 f95 f03 f08 f18`
   - **Dash / SQL / Pascal** (`--`, `/* */`, `{- -}`, `{ }` / `(* *)`): `sql lua hs ada adb ads vhd vhdl elm pas dpr`
   - **Semicolon / Percent / Batch** (`;` / `%` / `REM` / `::` / `'`): `asm s erl hrl clj cljs cljc lisp scm el bat cmd vbs` (plus `.m` when first-line heuristic detects MATLAB/Octave)

2. **Idea A — Structured extraction (`seeky-extract`):**
   - Route `DocumentFormat::CodeText` from `TextExtractor` to a dedicated `CodeExtractor` (or `build_code` inside `formats/code.rs`) that still enforces `read_text`, binary detection, per-format byte/char caps, resumable `start_char`, and `Locator::Line`.
   - Preserve 100% of non-empty text (satisfying SPEC-0008-R5, FTS5 lexical search, snippets, and preview).
   - Emit `BlockKind::Paragraph` for comments/docstrings, `BlockKind::Heading { level }` for declarations (level 1 for module/namespace/class/struct/trait/interface/program; level 2 for function/method/subroutine/procedure), and `BlockKind::Code` for body lines.
   - Populate `chunk_headings` for `FileClass::Code` from `document.blocks` even when the deployed default `poc-v1` window is active, so code passages carry in-document declaration context without altering `FileClass::Document`.

3. **Idea B — Semantic distillation for `FileClass::Code` (`seeky-extract` + `seeky-engine`):**
   - Keep **all** passages in `passages` and FTS5 (full lexical recall for variables, constants, error messages, and API calls).
   - Add a pure, deterministic helper `seeky_extract::distill_code_embedding_input(ext, heading_path, text) -> Option<String>`:
     - Extracts comments/docstrings and declaration lines from the passage using the same lexical family rules.
     - Applies deterministic identifier splitting (`camelCase`, `PascalCase`, `snake_case`, `kebab-case` → space-separated tokens, preserving original terms alongside or normalized) so multilingual text embedders match natural-language queries in Portuguese and English against symbol names.
     - Prepends `heading_path` (when present, also identifier-split) in the versioned format; **never** includes filename, extension, or folder path (SPEC-0008-R18).
     - Returns `None` if the passage contains only body code with no comments/docstrings/declarations.
   - **Short-file fallback:** If every passage of a `FileClass::Code` file yields `None` (e.g., an uncommented 20-line shell script), fall back to embedding passage 0 with identifier-split text so the file remains semantically reachable.
   - **No SQLite schema migration:** `files.file_class` and `files.ext` already exist in v11 (`crates/seeky-store/src/schema.rs`). The semantic lane (`crates/seeky-engine/src/indexing/lanes.rs`) computes the distilled input for `FileClass::Code` passages and treats intentionally skipped body-only passages as satisfied for semantic completion (never marking the file partial).

### Rejected alternatives

| Alternative | Why rejected |
|---|---|
| `tree-sitter` with per-language grammars | Adds 30–50+ C grammar crates, multi-MB binary growth, per-grammar license audits (ADR-0022), and build/fuzz maintenance for an opt-in feature. |
| Drop code bodies during extraction | Breaks lexical search for error messages, constants, and API calls; breaks line-accurate snippets and preview; violates SPEC-0008-R5. |
| Separate `semantic_text` SQLite column (schema v12) | Adds migration complexity and disk overhead for an opt-in class; deterministic distillation at semantic-lane time takes microseconds and keeps `embedding_cache` hits intact. |
| Embed every code passage verbatim with a separate code-embedding model | Violates single-text-vector-space simplicity and adds a large second model download (D2 budget, ADR-0037). |

## Waves

### Wave 1 — ADR, spec amendment, and extension expansion

- [x] S1.1 Write ADR-0075 (code semantic distillation policy and fallback rule) and amend SPEC-0008 (v0.16: Appendix A expanded `Code` extensions, Appendix B `CodeText` block kinds, R31 code semantic distillation); update ADR and spec indexes.
- [x] S1.2 Add the new `FileClass::Code` extensions to `SUPPORTED_EXTENSIONS` in `crates/seeky-core/src/extraction.rs` and update conformance/classification tests.

**Acceptance:** ADR-0075 is accepted (maintainer or delegated reviewer); SPEC-0008 v0.16 passes `python tools/spec-tests/spec_tests.py --check` (with R31 marked `Open` until Wave 3); all new extensions classify as `(DocumentFormat::CodeText, FileClass::Code)` and are never indexed when `index.code_indexing` is off.
**Tests:** `expanded_code_extensions_classify_as_code_and_stay_opt_in`, `every_supported_format_has_an_extractor`, `binaries_archives_and_media_are_never_classified`.

### Wave 2 — Structured 5-family code extractor (Idea A)

- [x] S2.1 Implement the 5-family lexical scanner (`C-like`, `Hash/Script`, `Fortran`, `Dash/SQL/Pascal`, `Semicolon/Percent/Batch`) and `CodeExtractor` in `crates/seeky-extract/src/formats/code.rs`, wired for `DocumentFormat::CodeText`.
- [x] S2.2 Add unit, golden, property, and malformed-input tests across all 5 families (including fixed-form `.f`/`.for`/`.f77` vs free-form `.f90`, multi-line block comments, docstrings, resumable `start_char`, and `Locator::Line` accuracy) and verify the `text` fuzz target covers `CodeExtractor`.

**Acceptance:** Every `CodeText` fixture yields ordered, disjoint spans covering 100% of non-whitespace text (SPEC-0008-R1, R5), accurate `Locator::Line`, `BlockKind::Paragraph` for comments/docstrings, `BlockKind::Heading` for declarations, and `BlockKind::Code` for bodies; zero panics on malformed/unterminated comments or strings.
**Tests:** `code_extractor_classifies_comments_and_declarations_across_five_families`, `fortran_fixed_and_free_form_comments_and_subroutines_are_classified`, `code_extractor_preserves_all_text_and_line_locators`, `code_extractor_handles_unterminated_comments_without_panic`, `resumed_code_extraction_advances_cleanly`.

### Wave 3 — Semantic distillation and engine wiring (Idea B)

- [x] S3.1 Implement `distill_code_embedding_input` and `split_identifiers` in `crates/seeky-extract/src/formats/code.rs` (exported from `seeky_extract`), with property tests verifying determinism, privacy (no path/filename), and fallback eligibility.
- [x] S3.2 Wire `FileClass::Code` heading-path propagation in `crates/seeky-engine/src/indexer.rs` and selective distilled embedding + short-file fallback in `crates/seeky-engine/src/indexing/lanes.rs` (both single-file and batched semantic paths), keeping `FileClass::Document` untouched and semantic coverage complete.
- [x] S3.3 Mark `SPEC-0008-R31` as `Implemented` with its named tests and verify `python tools/spec-tests/spec_tests.py --check`.

**Acceptance:** For `FileClass::Code`, FTS5 indexes 100% of passages (exact body tokens still match), while the semantic lane embeds only distilled high-signal passages (or passage 0 fallback for uncommented files) with identifier splitting and `heading_path`; files report complete semantic coverage; `FileClass::Document` passages and vectors are unchanged.
**Tests:** `code_distillation_extracts_comments_declarations_and_splits_identifiers` (`SPEC-0008-R31`), `code_distillation_skips_pure_body_passages_and_keeps_fts_searchable` (`SPEC-0008-R31`), `uncommented_short_code_file_falls_back_to_first_passage_embedding` (`SPEC-0008-R31`), `code_embedding_input_never_contains_filename_or_path` (`SPEC-0008-R18`), `code_semantic_backfill_marks_file_complete_when_body_passages_are_skipped`, `document_embedding_input_is_unchanged_by_code_distillation`.

### Wave 4 — Mini-evaluation (`code_enabled`) and closeout

- [x] S4.1 Build a small, synthetic, redistributable multilingual (en + pt) `code_enabled` evaluation set (C, C++, Fortran 77/90, PHP, Shell, Python, Rust, SQL — 34 files + 1 document, 28 queries with qrels) and run a controlled before/after comparison measuring vector count, embedding-input size, indexing time, and lexical-only retrieval quality (nDCG@10, MRR@10); the hybrid semantic arm is queued in `maintainer-queue.md`.
- [x] S4.2 Commit the benchmark report under `docs/benchmarks/results/2026-12-06-code-semantic-distillation/report.md`, update `CHANGELOG.md`, and close out the plan.

**Acceptance:** Benchmark report is committed with unedited measurements comparing verbatim vs. distilled code embeddings on vector count, indexing time, and retrieval quality; any quality regression > 1.0 nDCG@10 is reported and blocks defaulting without resolution.
**Tests:** Full §5 green suite (`cargo fmt`, `cargo clippy` with and without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`).

## Affected files and modules

- `docs/adr/0075-code-semantic-distillation.md` (new), `docs/adr/README.md`
- `docs/specs/SPEC-0008-document-extraction.md`, `docs/specs/README.md`
- `crates/seeky-core/src/extraction.rs` (expanded `SUPPORTED_EXTENSIONS` table)
- `crates/seeky-extract/src/formats/code.rs` (new), `crates/seeky-extract/src/formats/mod.rs`, `crates/seeky-extract/src/formats/text.rs`, `crates/seeky-extract/src/registry.rs`, `crates/seeky-extract/src/lib.rs`
- `crates/seeky-engine/src/indexer.rs`, `crates/seeky-engine/src/indexing/lanes.rs`, `crates/seeky-engine/tests/extraction_wiring.rs`
- `crates/seeky-store/src/db.rs` (only if a helper is needed to fetch `(file_class, ext)` alongside passages in the semantic lane; no schema change)
- `bench/` or `crates/seeky-extract/tests/fixtures/code/` + `docs/benchmarks/results/2026-12-06-code-semantic-distillation/report.md`
- `CHANGELOG.md`

**Public contracts affected (AGENTS.md §4.2):**
- `seeky_core::classify_extension` / `SUPPORTED_EXTENSIONS` (additive: new opt-in `FileClass::Code` entries only; existing installs unaffected unless `index.code_indexing` is enabled).
- `ExtractedDocument` blocks for `DocumentFormat::CodeText` (enriched from all-`Code` to `Heading`/`Paragraph`/`Code`; offsets and `text` unchanged).
- Semantic embedding input for `FileClass::Code` (changes cached embedding inputs for code files only; existing document caches and indexes are unaffected).

## Risks and rollback

- **Risk 1: Heuristic false positives/negatives in declaration or comment detection** (e.g., `#` inside a string literal, or unusual C++ template signatures).
  - *Mitigation:* Handle single/double-quoted string literals with escapes in the scanner; keep declaration matchers conservative and test tricky cases per family; remember FTS5 still indexes 100% of the text, so a missed declaration never hides the file lexically.
- **Risk 2: Semantic coverage mismatch in `lanes.rs`** (skipping body-only passages could cause repeated re-enqueueing if a query checks `indexed_vectors < total_passages`).
  - *Mitigation:* Audit every caller of `indexed_passage_ids_for_file` and semantic-pending queries in Wave 3 and add a dedicated integration test asserting zero re-enqueue loops after a code file finishes semantic backfill.
- **Risk 3: Quality regression on uncommented code corpora.**
  - *Mitigation:* Short-file/uncommented fallback embeds passage 0 with identifier splitting; Wave 4 mini-evaluation measures quality before closeout.
- **Rollback:** Each wave is an independent commit on `plan/code-extraction-and-semantic-distillation`. Reverting Wave 3 restores verbatim code embedding with no schema migration; reverting Wave 2 restores `build_plain`; reverting Wave 1 restores the 45-extension list.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|

*(All open questions resolved at approval; see Decisions D1–D2.)*

## Decisions

### D2 — Uncommented code file semantic fallback (2026-12-06)

- By: maintainer
- Options: (a) Passage 0 only with identifier splitting; (b) Up to 2 passages
- Chosen: (a) Passage 0 only, because it covers the file header/entry point while bounding CPU and vector cost (P1, P4).
- Revert: Adjust fallback limit in `lanes.rs` and ADR-0075.

### D1 — Include `.m` with first-line Objective-C vs MATLAB/Octave heuristic (2026-12-06)

- By: maintainer
- Options: (a) Defer `.m`; (b) Include `.m` with first-line heuristic (`%`/`function` → Percent/MATLAB vs `#import`/`@interface`/`@implementation`/`//`/`/*` → C-like/Objective-C) plus `.mm` in C-like
- Chosen: (b) Include `.m` with first-line heuristic and `.mm` in C-like, so both MATLAB/Octave and Objective-C/C++ files are supported cleanly without external dependencies.
- Revert: Remove `.m`/`.mm` from `SUPPORTED_EXTENSIONS` and SPEC-0008 Appendix A.

## Log

- 2026-12-06 — agent — draft plan written (`docs/plans/2026-12-06-code-extraction-and-semantic-distillation/plan.md`).
- 2026-12-06 — maintainer — plan approved (D1: `.m` with first-line heuristic + `.mm`; D2: passage-0 fallback).
- 2026-12-06 — agent — `S1.1` landed: ADR-0075 accepted and SPEC-0008 v0.16 amended (Appendix A, Appendix B, R31); next `S1.2`.
- 2026-12-06 — agent — `S1.2` landed: 50 new opt-in `FileClass::Code` extensions added to `seeky-core` with classification tests; Wave 1 complete, next `S2.1`.
- 2026-12-06 — agent — `S2.1` landed: 5-family lexical scanner and `CodeExtractor` implemented in `crates/seeky-extract/src/formats/code.rs` and wired in `registry.rs`; next `S2.2`.
- 2026-12-06 — agent — `S2.2` landed: 5-family classification, Fortran fixed/free-form, `.m` heuristic, line-locator, unterminated-comment, and resumption tests added; Wave 2 complete, next `S3.1`.
- 2026-12-06 — agent — handed off cleanly after Wave 2 (`Owner: unassigned`); ready for next agent to resume at `S3.1` on branch `plan/code-extraction-and-semantic-distillation`.
- 2026-12-06 — agent — `S3.1` landed: `split_identifiers` and `distill_code_embedding_input` exported from `seeky_extract`, with unit and property tests (privacy, determinism, fallback eligibility); next `S3.2`.
- 2026-12-06 — agent — `S3.2` landed: code `chunk_headings` derived from extracted declarations in the default window; the semantic lane distils code passages, skips pure bodies, falls back to passage 0, and coverage/backfill treat a done code file as complete. `S3.3` landed in the same commit: SPEC-0008 v0.17 marks R31 Implemented; the six named tests pass and `spec_tests.py --check` is clean. Wave 3 complete, next `S4.1`.
- 2026-12-06 — agent — `S4.1` landed: committed the 35-file `code-semantic-distill` corpus and 28-query judgment set; the fake-embedder A/B measured 90→46 vectors (-48.9 %) and 82,461→9,455 embedding-input characters (-88.5 %) with 35/35 files complete; lexical-only control nDCG@10 0.7737 / MRR@10 0.7742. The hybrid semantic arm is queued because the host has no model assets.
- 2026-12-06 — agent — `S4.2` landed: report committed, `seeky-bench` accepts the focused corpus and turns code indexing on for `--code-enabled`, CHANGELOG updated, plan done.
- 2026-12-27 — llm:claude-opus-5-6 — The queued arm with the embedding model is answered by step S8.4 of plan
  `2026-12-25-search-ranking`: whole code against its comments and declarations is a tie, so the recipe stays.
