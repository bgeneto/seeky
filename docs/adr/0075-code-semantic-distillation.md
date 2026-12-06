# ADR-0075 — Structured code extraction and semantic distillation for `FileClass::Code`

- **Status:** Accepted (maintainer directive, 2026-12-06)
- **Date:** 2026-12-06
- **Related:** [ADR-0024](0024-source-code-indexing-opt-in.md), [ADR-0021](0021-no-generative-models-in-product.md), [ADR-0022](0022-permissive-license-gate.md), [ADR-0069](0069-defer-structure-chunking-default.md); [SPEC-0008](../specs/SPEC-0008-document-extraction.md) v0.16 (Appendix A, Appendix B, R31); plan [`2026-12-06-code-extraction-and-semantic-distillation`](../plans/2026-12-06-code-extraction-and-semantic-distillation/plan.md)

## Context

Under [ADR-0024](0024-source-code-indexing-opt-in.md), source-code indexing is opt-in (`index.code_indexing`, off by default). When a user enables it, the engine previously extracted every line of `DocumentFormat::CodeText` as a flat `BlockKind::Code` and embedded every passage verbatim through the general-purpose multilingual text embedder.

For a CPU-first local file finder (vision P1, P4, P5), embedding raw code bodies verbatim has two drawbacks:

1. **High CPU and vector-storage cost:** Boilerplate code (loops, imports, braces, repetitive error checks) consumes embedding inference and vector-index bytes while adding little natural-language semantic signal.
2. **Noisy semantic retrieval:** General-purpose multilingual embedders match natural-language queries best against comments, docstrings, and declaration names (functions, classes, structs, modules, subroutines), especially when compound identifiers (`camelCase` / `snake_case`) are split into words. Meanwhile, exact symbol names, constants, API calls, and error strings are already served accurately and cheaply by full-text lexical search (FTS5).

At the same time, dropping code bodies during extraction would break lexical search, line-accurate snippets, preview, and `SPEC-0008-R5`. Adding per-language `tree-sitter` C grammars for 70+ extensions would also bloat binary size and license/fuzz maintenance for an opt-in feature.

## Decision

1. **Five lightweight, zero-dependency lexical families.** `seeky-extract` classifies `DocumentFormat::CodeText` using five pure-Rust lexical families (`C-like`, `Hash/Script`, `Fortran`, `Dash/SQL/Pascal`, `Semicolon/Percent/Batch`). For the ambiguous `.m` extension, a deterministic first-line content heuristic distinguishes Objective-C (`C-like`) from MATLAB/Octave (`Percent`).
2. **Full text preserved for lexical search, snippets, and preview.** Structured code extraction preserves 100% of non-whitespace source text with `Locator::Line` offsets (SPEC-0008-R1, R5), while classifying comments/docstrings as `BlockKind::Paragraph`, declarations as `BlockKind::Heading { level }`, and code bodies as `BlockKind::Code`. All passages continue to enter FTS5.
3. **Deterministic semantic distillation for `FileClass::Code`.** In the semantic lane, `FileClass::Code` passages are embedded using a deterministic, extractive distilled input (compliant with ADR-0021):
   - Extract comments/docstrings and declaration lines from the passage, plus its in-document `heading_path` when present.
   - Apply deterministic identifier splitting (`camelCase`, `PascalCase`, `snake_case`, `kebab-case`) to declaration and heading tokens in the embedding input so multilingual models can match natural-language queries against symbol names.
   - Never include the file name, folder path, or extension in the embedding input (SPEC-0008-R18).
   - Skip pure-body passages that contain no comments, docstrings, or declarations from vector embedding (no vector entry created, no inference spent), while treating those skipped passages as satisfied for semantic completion so the file is never marked partial.
4. **Passage-0 fallback for uncommented code files.** If every passage of a `FileClass::Code` file yields no distilled semantic signal (for example, a short uncommented shell script), the semantic lane falls back to embedding **passage 0 only** with identifier splitting applied, keeping the file semantically reachable while bounding CPU and vector cost.
5. **No schema migration and no impact on `FileClass::Document`.** Distillation is computed deterministically from `(file.ext, passage.heading_path, passage.text)` in the semantic lane without changing SQLite schema v11. `FileClass::Document` extraction, chunking, lexical indexing, and embeddings remain byte-for-byte unchanged.
6. **Expanded opt-in code extension list.** SPEC-0008 Appendix A is expanded with common programming, scripting, hardware-description, shader, and IDL extensions that map cleanly onto the five lexical families; all remain `FileClass::Code` (opt-in, never opened directly with OS handlers per ADR-0024).

## Consequences

- Enabling `index.code_indexing` spends significantly less CPU time and vector storage on code folders while keeping 100% lexical recall in FTS5 and improving natural-language semantic matching over comments and declarations.
- Editing only the body of a function without changing its comments or signature preserves the distilled embedding input and increases `embedding_cache` hit rates.
- Default-mode (`FileClass::Document`) benchmarks, goldens, and smoke gates are completely unaffected.
- **Forbidden:** dropping code bodies from `ExtractedDocument.text` or FTS5; adding `tree-sitter` grammars for `CodeText` without a superseding ADR and binary-size/license review; including file names or paths in distilled code embedding inputs; marking a code file partial solely because pure-body passages were skipped for semantic embedding.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Embed every code passage verbatim | High CPU and vector-storage cost on boilerplate; weaker natural-language semantic signal. |
| Drop code bodies during extraction | Breaks FTS5 recall for constants/errors/API calls, breaks line-accurate snippets and preview, violates SPEC-0008-R5. |
| Per-language `tree-sitter` grammars | Multi-MB binary growth, per-grammar license audit (ADR-0022), and build/fuzz maintenance out of proportion for an opt-in feature. |
| Persist a separate `semantic_text` column (schema v12) | Unnecessary migration complexity and disk overhead; deterministic distillation in the semantic lane takes microseconds. |
| Fallback embedding more than 1 passage on uncommented files | Increases CPU/vector cost on generated or uncommented source files with diminishing returns; passage 0 captures the file header and entry point. |

## Evidence

- Maintainer directive and plan approval, 2026-12-06 ([plan](../plans/2026-12-06-code-extraction-and-semantic-distillation/plan.md), D1–D2).
- Follow-up measurement: Wave 4 `code_enabled` mini-evaluation report (`docs/benchmarks/results/2026-12-06-code-semantic-distillation/report.md`).
