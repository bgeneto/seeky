# ADR-0087 — Layered text encoding detection (`encoding_rs` + `chardetng`) and lossy-file backfill

- **Status:** Accepted (maintainer approval via plan `2026-12-08-text-encoding-detection-and-backfill`, 2026-12-08)
- **Date:** 2026-12-08
- **Related:** [vision.md](../product/vision.md) (P3, P4, P5), [ADR-0022](0022-permissive-license-gate.md), [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md), [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) (R58, schema v13), [SPEC-0008](../specs/SPEC-0008-document-extraction.md) (R7, R34), [SPEC-0017](../specs/SPEC-0017-local-diagnostics-and-logging.md), plan [`2026-12-08-text-encoding-detection-and-backfill`](../plans/2026-12-08-text-encoding-detection-and-backfill/plan.md)

## Context

`crates/seeky-extract/src/read.rs` previously decoded only UTF-16 LE/BE with a BOM and UTF-8; all other byte sequences fell through to `String::from_utf8_lossy`, replacing every non-ASCII byte with `U+FFFD` (``). On real-world legacy single-byte and multibyte text files — especially Portuguese/Western European Windows-1252 and ISO-8859-1 `.tex`, `.txt`, `.csv`, `.html`, `.eml`, and source files, as well as Windows-1251, Shift-JIS, and GB18030 documents — diacritics and non-Latin characters were silently stripped into `U+FFFD`. This degraded both retrieval quality (broken stems, lost diacritics in FTS5 and embeddings) and preview readability, violating P5 (Multilingual-first).

Additionally, while `ExtractionStats.lossy_replacements` was already computed in `seeky-extract`, it was not persisted in `seeky-store`. Existing v12 databases therefore had no record of which already-indexed text files had suffered `U+FFFD` corruption.

## Decision

1. **Dependencies (`seeky-extract` only):** Adopt Mozilla's WHATWG encoding stack — `encoding_rs` and `chardetng` (both dual-licensed `Apache-2.0 OR MIT`, permitted by ADR-0022) — as workspace dependencies restricted in `deny.toml` (`wrappers = ["seeky-extract"]`) to `crates/seeky-extract` (SPEC-0001 boundary).
2. **Layered decoding contract (`SPEC-0008-R34`, amending `SPEC-0008-R7`):**
   - Empty input returns `""` with `0` replacements.
   - Explicit BOMs (`UTF-16LE`, `UTF-16BE`, `UTF-8`) are honored first.
   - Before the NUL-byte binary gate rejects a buffer, a bounded prefix probe detects UTF-16 LE/BE without BOM (alternating NULs with printable ASCII in the opposite lane) and validates the decoded control-character ratio. Non-UTF-16 buffers exceeding the NUL ratio threshold (`> 2%`) still fail with `ExtractError::Binary`.
   - **Zero-overhead UTF-8 fast path:** `std::str::from_utf8` runs before any hint probe or statistical detector; valid UTF-8 returns immediately with `0` replacements and zero detector overhead.
   - **Format-aware header hints (first ≤ 4 KiB):** Format extractors pass an `EncodingHint` selecting header probes for HTML (`<meta charset>` and `<meta http-equiv="Content-Type">`), XML (`<?xml ... encoding="...">`), LaTeX (`\usepackage[...]{inputenc}` and `% !TeX encoding = ...`), and source coding cookies (PEP 263 / Emacs / Vim in the first 2 lines), resolved through `encoding_rs::Encoding::for_label` (with LaTeX aliases such as `latin1`, `latin9`, `ansinew`, `cp1252`, `cp850`, `applemac`, `utf8`).
   - **Statistical fallback and hint validation:** When no hint resolves, or when a declared hint produces replacement characters, `chardetng::EncodingDetector` runs on a bounded sample (up to 64 KiB) with `allow_utf8 = false` (since strict UTF-8 already failed), defaulting to `WINDOWS_1252` when ambiguous. If both a hint and statistical guess exist, the decoding with strictly fewer replacements wins.
   - **Binary gate preserved:** After decoding, the decoded control-character ratio check (`> 2%`, counting C0 and C1 control characters outside `\t`/`\n`/`\r`/`\x0C`) still rejects binary blobs as `ExtractError::Binary`, and actual `U+FFFD` replacement counts are recorded in `lossy_replacements`. No document bytes or decoded text are logged (SPEC-0017).
3. **Schema v13 persistence (`SPEC-0006-R58`):** Forward in-place migration v12 → v13 adds `files.lossy_replacements INTEGER NOT NULL DEFAULT 0` and persists the extractor's `lossy_replacements` count on file commit. Existing v12 databases migrate without quarantine or full reindex.
4. **One-time async startup backfill (`SPEC-0006-R58`, Decision D1):** On databases where `store_meta['encoding_backfill_v1']` is unset, an asynchronous background scheduler task scans only indexed text-class files (`PlainText`, `Markdown`, `Code`, `Html`, `Mail`, `Rtf` / Appendix A text extensions) whose stored passages contain `\u{FFFD}` (short-circuiting on the first `\u{FFFD}` per file) or whose `lossy_replacements > 0`, re-enqueues only those files in the fast lane, and sets `store_meta['encoding_backfill_v1'] = '1'` so subsequent startups perform zero work. PDFs, Office documents, images, and clean UTF-8 files are never touched.

## Consequences

- **Positive:** Legacy Portuguese, European, Cyrillic, and CJK text/LaTeX/HTML/mail/code files decode cleanly with exact Unicode characters and `lossy_replacements == 0`; valid UTF-8 indexing throughput is unaffected; existing upgraded databases automatically repair corrupted text files once in the background without impacting startup latency (S* budget).
- **Negative:** Adds ~150–250 KiB to the release binary (two pure-Rust crates in `seeky-extract`) and one additive integer column to `files`.
- **Forbidden:** Adding `encoding_rs` or `chardetng` outside `seeky-extract`; running `chardetng` on valid UTF-8 inputs; weakening the NUL or decoded control-character binary gates; running the backfill synchronously inside `Engine::open`; or modifying user files on disk.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Hand-rolled UTF-8 → Windows-1252 fallback only | Fixes Western European files but silently garbles Cyrillic (`Windows-1251`), Japanese (`Shift-JIS`), Chinese (`GB18030`), Korean (`EUC-KR`), and Central European (`ISO-8859-2`), violating P5. |
| `uchardet` (C++ FFI) | Adds a C++ build dependency and unsafe FFI surface with higher maintenance cost than pure-Rust `chardetng`. |
| `chardet` (Rust port) | Lower accuracy on short files and still requires `encoding_rs` for decoding. |
| Force full reindex of all files on upgrade | Unacceptable CPU/UX cost on large libraries with PDFs and images; targeted backfill repairs only affected text files. |
| Synchronous backfill in `Engine::open` | Risks regressing cold-start latency (R5 / S* budgets) on large 100k-file databases. |

## Evidence

- Plan [`2026-12-08-text-encoding-detection-and-backfill`](../plans/2026-12-08-text-encoding-detection-and-backfill/plan.md) (approved 2026-12-08)
- `cargo deny check` license and wrapper verification (Wave 1)
- Named unit, property, migration, and integration tests for `SPEC-0008-R7`, `SPEC-0008-R34`, and `SPEC-0006-R58` plus UTF-8 / 1 MiB legacy decode latency check (Waves 2–3)
