# ADR-0077 — Zero-model deterministic document context enrichment (`T1a`)

- **Status:** Accepted (maintainer `/goal` directive + Wave 2 bake-off evidence, 2026-12-06)
- **Date:** 2026-12-06
- **Related:** [ADR-0021](0021-no-generative-models-in-product.md), [ADR-0030](0030-lexical-engine-and-analyzer.md), [ADR-0066](0066-compact-sqlite-v11-storage.md), [ADR-0068](0068-structure-aware-chunking-default.md), [ADR-0069](0069-defer-structure-chunking-default.md), [ADR-0075](0075-code-semantic-distillation.md); [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) (R56), [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) (R60), [SPEC-0008](../specs/SPEC-0008-document-extraction.md) (R32), [SPEC-0010](../specs/SPEC-0010-ranking-pipeline.md) (R69); [Wave 2 bake-off report](../benchmarks/results/2026-12-06-contextual-retrieval-bakeoff/report.md); plan [`2026-12-06-contextual-document-retrieval`](../plans/2026-12-06-contextual-document-retrieval/plan.md)

## Context

Real-world personal and administrative files — utility bills, PIX/wire bank transfers, proofs of payment, tax forms (`IRPF`, `DARF`, `W-2`, `1099`), civil certificates with cryptic filenames, and table-only CSV/PDF files — suffer from two retrieval gaps:

1. **Numeric date and format mismatch:** Documents carry numeric reference dates (`03/2026`, `07/2019`, `12/03/2026`) while users query with natural-language month names in Portuguese or English (`"conta de energia março 2026"`, `"energy bill march 2026"`).
2. **Tabular and numeric noise in dense embeddings:** Prose-trained bi-encoders (`bekko-a8m`) are diluted by 48-digit barcode strings, NF-e/E2E transaction keys, legal footer boilerplate, and flattened table rows lacking column-header context.

The Wave 2 paired bake-off ([report](../benchmarks/results/2026-12-06-contextual-retrieval-bakeoff/report.md)) evaluated `B0_lex`, `B0_hybrid`, `T1a` (zero-model deterministic enrichment), `T1b` (zero-shot prototype matching), and `T3` (`opensearch-neural-sparse-encoding-multilingual-v1`) on `sdc-context-dev` (72 docs, 48 positive + 18 hard-negative queries) and `sdc-smoke dev` (200 docs, 40 queries) with `bekko-a8m@c721113d` ONNX CPU:

- **`T1a`** gained **+10.68 nDCG@10** (`95% CI [+3.18, +18.34]`, statistically significant) on `sdc-context-dev` (`pt`: `+22.47`, `cross_lingual`: `+10.28`, `Success@1`: `+14.58`), with **0.0% (0/18) false-positive pollution**, **+2.44 nDCG@10** on `sdc-smoke dev`, **0 MB download**, and **0.05 ms/doc** extraction cost.
- **`T1b`** regressed `T1a` (`-1.58` nDCG@10) and introduced `22.2%` negative-query false positives.
- **`T3`** tied `T1a` (`+1.42 [-2.57, +4.97]`) at ~20× CPU cost (`222.6 ms/doc`) and `77.8%` negative-query sparse expansion noise.
- **`T4`** (tiny SLM) was dropped by maintainer decision (`D2`) on CPU time and complexity grounds, keeping `vision.md` P6 and `ADR-0021` untouched.

## Decision

1. **Deterministic zero-model enrichment (`T1a`) in `seeky-extract` (`SPEC-0008-R32`).** For `FileClass::Document` files, `seeky-extract` provides pure-Rust, zero-dependency helpers:
   - **Locale-aware bilingual date normalization:** detects primary/reference numeric dates (`MM/YYYY`, `YYYY-MM-DD`, `DD/MM/YYYY`, `MM/DD/YYYY`), disambiguates ambiguous dates using document language (`pt` → `DD/MM`, `en` → `MM/DD`), suppresses secondary/due/expiration dates (`Vencimento`, `Due Date`, `Statement Date`, `Validade`, `Devolução`, `Return`, `Ship Date`, `DOB`) to avoid month false positives, and emits normalized `YYYY-MM` + bilingual `pt`/`en` month-year tokens.
   - **Table-aware header-cell linearization:** pairs CSV and pipe-delimited table headers with row cells (`Header: Value | ...`) while leaving non-tabular prose unchanged.
   - **De-noised document head builder:** strips barcode digit runs, long numeric/E2E/NF-e keys, and boilerplate footer lines, linearizes tables, and caps cleanly at whitespace. It never accepts or includes file names, folder paths, or extensions (`SPEC-0008-R18`).
2. **Schema v12 (`files.doc_context`) with idempotent v11 → v12 forward migration (`SPEC-0006-R56`).** SQLite `user_version` advances from `11` to `12` by adding a nullable `doc_context TEXT` column to `files` (`ALTER TABLE files ADD COLUMN doc_context TEXT;`). Existing v11 databases upgrade in place without data loss or quarantine.
3. **Zero-extra-latency FTS5 indexing on passage 0 (`SPEC-0006-R56`, `SPEC-0010-R69`).** When indexing passage `ordinal = 0` of a `FileClass::Document` into a contentless FTS5 table (`lexical_fts_<id>`), the store appends `\n<doc_context>` to the FTS5 text input (both on `CommitFile` and on `rebuild_lexical_instance`). `passages.text_zstd` remains verbatim extracted text so `doc_context` **never** leaks into extractive snippets or previews (`SPEC-0011`). `FileClass::Code` files store `doc_context = NULL` and are unaffected.
4. **Zero-extra-inference semantic enrichment on passage 0 (`SPEC-0007-R60`).** In the semantic lane, passage `ordinal = 0` of a `FileClass::Document` is embedded using `build_denoised_doc_head(passage0_text)` plus its `heading_path` (when present) and `doc_context` (when non-empty), adding **zero extra `bekko-a8m` inference calls** and **zero extra vectors** while preserving rename-invariance and content-addressed `embedding_cache` reuse. Passages `ordinal > 0` keep `heading_path + "\n" + text`.

## Consequences

- Every user gets the `T1a` retrieval lift in both Instant (lexical-only) and Hybrid/Refined stages with **0 MB** extra download, **0** extra models, **0** extra search latency (`S1`/`S2`), and **0** extra embedding calls (`I3`).
- `vision.md` P6 and `ADR-0021` remain completely untouched (100% non-generative).
- Existing v11 databases upgrade smoothly to v12 in place; existing files acquire `doc_context` on next edit/reindex.
- **Forbidden:** including file names, folder paths, or extensions in `doc_context` or `build_denoised_doc_head`; mutating `passages.text_zstd` or surfacing `doc_context` in user-visible snippets; applying `doc_context` to `FileClass::Code` files.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| `T1b` zero-shot prototype taxonomy tags | Regressed `T1a` (`-1.58` nDCG@10) and caused `22.2%` negative-query false positives in Wave 2. |
| `T3` OpenSearch multilingual learned sparse | Statistical tie with `T1a` (`+1.42 [-2.57, +4.97]`) at ~20× CPU cost (`222.6 ms/doc`) and ~170–670 MB download. |
| `T4` tiny SLM document context cards | Dropped per `D2` on laptop CPU indexing time and complexity grounds. |
| Separate FTS5 virtual table + separate doc-head vector table | Doubles FTS5/vector query round-trips and adds 1 extra embedding call per file when enriching passage 0 achieves the same signal at 0 extra inference calls and 0 extra query latency. |

## Evidence

- Wave 2 paired bake-off report: [`docs/benchmarks/results/2026-12-06-contextual-retrieval-bakeoff/report.md`](../benchmarks/results/2026-12-06-contextual-retrieval-bakeoff/report.md) and [`raw/results.json`](../benchmarks/results/2026-12-06-contextual-retrieval-bakeoff/raw/results.json).
- End-to-end Rust verification (`S3.4`) on `sdc-smoke dev` and `sdc-context-dev` via `seeky-bench`.
