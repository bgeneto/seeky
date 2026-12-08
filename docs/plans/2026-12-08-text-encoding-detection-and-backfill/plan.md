# SOTA Text Encoding Detection and Lossy-File Backfill

- **Status:** done
- **Owner:** antigravity-encoding
- **Approved:** maintainer (2026-12-08)
- **Updated:** 2026-12-08
- **Branch:** `plan/2026-12-08-text-encoding-detection-and-backfill`
- **Records:** ADR-0087, SPEC-0006 (v12→v13 migration, R58), SPEC-0008 (R7 amendment, R34)

## Current state

- **Next:** none (all waves S1.1–S3.3 complete; ready for review/merge).
- **Work in progress:** none.
- **Verify before continuing:** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo deny check && python tools/spec-tests/spec_tests.py --check && python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - `crates/seeky-extract/src/read.rs` currently decodes only UTF-16 LE/BE with BOM and UTF-8; all other encodings fall through to `String::from_utf8_lossy`, replacing accented bytes (e.g., Windows-1252 / ISO-8859-1 Portuguese `.tex` / `.txt` / `.html` files) with `U+FFFD`.
  - Both `encoding_rs` and `chardetng` are dual-licensed `Apache-2.0 OR MIT` (allowed by ADR-0022; verify transitive graph with `cargo deny check`).
  - Existing databases at schema v12 do not persist `lossy_replacements`. The one-time backfill must find already-indexed text-class files containing `U+FFFD` in their stored passages without reindexing PDFs, Office files, images, or clean UTF-8 files.
  - Keep the fast path (`std::str::from_utf8`) zero-allocation/zero-detector for valid UTF-8 so indexing throughput on modern corpora does not regress.

## Context and goal

In `crates/seeky-extract/src/read.rs` (`decode`, lines 113–167), Seeky checks only for UTF-16 LE/BE BOMs and UTF-8 BOM, then calls `String::from_utf8_lossy(bytes)`. Any legacy single-byte or multibyte encoding — most visibly Windows-1252 / ISO-8859-1 files common in older Portuguese, Spanish, French, and German `.tex`, `.txt`, `.csv`, `.html`, `.eml`, and source files — has every non-ASCII character replaced with `U+FFFD` (``).

Observed impact on real Portuguese `.tex` files:
- Words like `Física`, `Brasília`, `Aprovação`, `Capítulo`, `Apêndice`, `título`, `Elétricos`, `Quânticos` are indexed and previewed as `Fsica`, `Braslia`, `Aprovao`, `Captulo`, `ttulo`, `Eltricos`, `Qunticos`.
- This degrades both **retrieval** (lexical tokens and semantic embeddings lose stems and diacritics) and **preview readability** (text context and snippets display replacement glyphs).
- `ExtractionStats.lossy_replacements` is already computed in `seeky-extract` (`read.rs`, `formats/*.rs`, `registry.rs`), but is not persisted in `seeky-store`, so existing indexes cannot identify previously corrupted files without inspecting stored passages.

**Goal:** decode legacy text encodings accurately using Mozilla's WHATWG stack (`chardetng` + `encoding_rs`) plus format-specific charset hints (LaTeX, HTML, XML, source coding cookies) with zero overhead on valid UTF-8, persist `lossy_replacements` in the store, and automatically re-enqueue already-indexed text-class files that suffered `U+FFFD` corruption on existing databases — without changing binary-file rejection (`SPEC-0008-R7`) or leaking user content into logs (`SPEC-0017`).

## Scope and non-scope

- **In scope:**
  - Add `encoding_rs` and `chardetng` (`Apache-2.0 OR MIT`, ADR-0022 compliant) to workspace dependencies and `crates/seeky-extract` only (SPEC-0001 boundary).
  - Layered encoding detection in `crates/seeky-extract/src/read.rs`:
    1. Explicit BOM (`UTF-8`, `UTF-16LE`, `UTF-16BE`).
    2. Strict UTF-8 fast path (`std::str::from_utf8`) — skips all detection when valid.
    3. Format-aware header hint probe (first ≤ 4 KiB, optional `EncodingHint` passed by format extractors):
       - HTML: `<meta charset="...">` and `<meta http-equiv="Content-Type" content="...; charset=...">` (WHATWG label resolution via `encoding_rs::Encoding::for_label`).
       - XML: `<?xml ... encoding="..."?>`.
       - LaTeX (`.tex`, `.sty`, `.cls`, `.bib`): `\usepackage[...]{inputenc}` (`latin1`, `latin9`, `ansinew`, `cp1252`, `cp850`, `applemac`, `utf8`), `% !TeX encoding = ...`.
       - Code/scripts: PEP 263 / Emacs / Vim coding cookie in the first 2 lines (`coding[:=]\s*([-\w.]+)`).
    4. Statistical detection via `chardetng::EncodingDetector` on a bounded sample (up to 64 KiB) with `allow_utf8 = false` (since strict UTF-8 already failed), falling back to `WINDOWS_1252` when ambiguous (WHATWG Latin-1 superset).
    5. Decode via `encoding_rs::Encoding::decode_without_bom_handling`, recording actual replacement count (`lossy_replacements`), and preserving the decoded control-character binary gate (`SPEC-0008-R7`).
  - Wire format-aware decoding across `formats/text.rs`, `formats/html.rs`, `formats/markdown.rs`, `formats/code.rs`, `formats/mail.rs`, and `formats/rtf.rs` (plus the legacy `extract.rs` helper if still reachable).
  - Persist `lossy_replacements INTEGER NOT NULL DEFAULT 0` on `files` via forward schema migration v12 → v13 (`crates/seeky-store/src/schema.rs`).
  - One-time startup backfill (`store_meta` key `encoding_backfill_v1`): on existing databases upgraded to v13, scan only indexed text-like files (`PlainText`, `Markdown`, `Code`, `Html`, `Mail`, `Rtf`) for stored passages containing `\u{FFFD}` (or `lossy_replacements > 0` for future runs), re-enqueue those files in the fast lane, and mark `encoding_backfill_v1 = 1` once enqueued so subsequent startups do zero work.
  - ADR-0087 documenting the dependency choice, layered decoding contract, and backfill rule; amendments to `SPEC-0008` and `SPEC-0006`.
  - Unit, property, migration, and integration tests covering Portuguese/European Windows-1252/ISO-8859-1, Shift-JIS, GB18030, Windows-1251, UTF-16 without BOM, binary rejection, and backfill idempotence.
- **Not in scope:**
  - Re-encoding or modifying user files on disk (Seeky is strictly read-only on user documents).
  - PDF/DOCX/PPTX/XLSX internal text encoding (PDFium and XML/ZIP extractors already handle their own encodings).
  - UI settings to manually override per-file encoding (detection should work automatically; revisit only if field evidence shows systematic ambiguity).
  - Markdown/HTML visual preview rendering (covered in the separate plan `2026-12-08-markdown-and-html-preview`).

## Approach and rejected alternatives

### Layered decoding design

```text
raw bytes
  ├─ empty? ──────────────────────────────────────────▶ Ok("")
  ├─ UTF-16 LE/BE BOM? ───────────────────────────────▶ decode_utf16 (existing)
  ├─ UTF-8 BOM? ──────────────────────────────────────▶ strip BOM
  ├─ NUL ratio > 2%? (except UTF-16 without BOM check) ▶ Err(ExtractError::Binary)
  ├─ std::str::from_utf8(bytes) == Ok(s)? ────────────▶ Ok(s), 0 replacements (fast path)
  ├─ format header hint (HTML/XML/LaTeX/coding cookie)
  │    └─ resolves via encoding_rs::Encoding::for_label? ─▶ decode with hinted encoding
  ├─ chardetng::EncodingDetector::guess(None, false) ──▶ decode with guessed encoding
  └─ control-char ratio > 2% on decoded text? ────────▶ Err(ExtractError::Binary)
```

Key edge cases handled explicitly:
- **UTF-16 without BOM:** before the NUL-byte binary gate rejects a file with ~50% NULs, check if alternating even/odd bytes are predominantly NUL with printable ASCII in the other lane (bounded prefix probe); if so, decode as UTF-16LE/BE and validate control-char ratio. Pure binary files (random zeros or non-alternating NULs) still fail with `ExtractError::Binary`.
- **Hint validation:** if a declared header hint (e.g., a copy-pasted `<meta charset="utf-8">` inside a file actually saved as Windows-1252) produces replacements, fall back to `chardetng` and pick the decoding with strictly fewer replacements.
- **Zero regression on `SPEC-0008-R7`:** random binary bytes without NULs still decode to high C0/C1 control ratios or invalid sequences and trip the binary gate; the existing test `mostly_text_with_few_bad_bytes_is_decoded_and_counted` is preserved/updated to test genuine unmappable bytes (e.g., invalid UTF-16 surrogate or `0x81`/`0x8D`/`0x8F`/`0x90`/`0x9D` unassigned Windows-1252 control bytes) alongside new legacy-encoding tests.

### Alternatives considered

| Option | Why not chosen |
|---|---|
| `chardetng` + `encoding_rs` (Mozilla WHATWG stack) | **Chosen.** Purpose-built for Firefox's real-world legacy encodings, pure Rust, SIMD-accelerated decoder, `Apache-2.0 OR MIT` (ADR-0022 allowed), ~150–250 KiB binary delta, actively maintained. |
| Hand-rolled UTF-8 → Windows-1252 fallback only | Solves Portuguese/Western Europe, but silently garbles Cyrillic (`Windows-1251`), Japanese (`Shift-JIS`), Chinese (`GB18030`), Korean (`EUC-KR`), and Central European (`ISO-8859-2`), violating P5 (Multilingual-first). |
| `uchardet` (C++ FFI) | Adds a C++ toolchain/build dependency and unsafe FFI surface for worse accuracy and larger maintenance cost than pure-Rust `chardetng`. |
| `chardet` (Rust port of Python chardet) | Unmaintained/lower accuracy on short files compared to `chardetng`, and still requires `encoding_rs` for actual decoding. |
| Force full reindex of all files on upgrade | Unacceptable UX/CPU cost on large libraries with PDFs and images; targeted backfill of only text-class files containing `\u{FFFD}` re-enqueues only the affected files. |

### Binding documents amended

- **ADR-0087** (new): adopts `encoding_rs` + `chardetng` in `seeky-extract`, specifies the layered decoding order, schema v13 `lossy_replacements` persistence, and one-time `U+FFFD` backfill.
- **SPEC-0008** (R7 amendment + R32): clarifies that non-UTF-8 text is detected and decoded via the layered pipeline before lossy fallback, and records the format-hint + statistical detection contract.
- **SPEC-0006** (R57): documents schema v13 (`files.lossy_replacements` + `encoding_backfill_v1` `store_meta` marker) and forward migration from v12.

## Waves

### Wave 1 — ADR, specs, and dependencies

- [x] S1.1 Write ADR-0087 and amend `SPEC-0008` (R7, R34) and `SPEC-0006` (v13 schema, R58); update ADR and spec indexes.
- [x] S1.2 Add `encoding_rs` and `chardetng` to workspace `Cargo.toml`, `crates/seeky-extract/Cargo.toml`, and `deny.toml` (`wrappers = ["seeky-extract"]`); verify `cargo deny check` passes cleanly.

**Acceptance:** ADR-0087 accepted; `cargo deny check` and `python tools/spec-tests/spec_tests.py --check` pass; binary-size delta is noted.
**Tests:** `cargo deny check`; `python tools/plan-status/plan_status.py --check`.

### Wave 2 — Layered encoding detection in `seeky-extract`

- [x] S2.1 Implement `EncodingHint` header probes (HTML `<meta charset>`, XML `encoding`, LaTeX `inputenc`/`!TeX encoding`, coding cookies) and `chardetng` + `encoding_rs` decoding in `crates/seeky-extract/src/read.rs`, keeping the strict UTF-8 fast path and binary guards.
- [x] S2.2 Wire format-specific hints through `formats/text.rs`, `formats/html.rs`, `formats/markdown.rs`, `formats/code.rs`, `formats/mail.rs`, `formats/rtf.rs` (and `read_text_with_hint`), plus UTF-16-without-BOM probe.
- [x] S2.3 Add microbenchmark / latency check confirming zero measurable regression on valid UTF-8 and bounded decode cost on 1 MiB legacy files.

**Acceptance:** Windows-1252 / ISO-8859-1 Portuguese `.tex` and `.txt`, Windows-1251, Shift-JIS, GB18030, UTF-16 (with and without BOM), and HTML `<meta charset>` files decode with `lossy_replacements == 0` and exact Unicode characters; binary files still return `ExtractError::Binary` with zero panics on malformed input.
**Tests (written first, SPEC-0008-R7 / R32):**
- `valid_utf8_takes_zero_replacement_fast_path`
- `windows1252_portuguese_latex_decodes_accents_without_replacements`
- `latex_inputenc_and_magic_comment_hints_select_declared_encoding`
- `html_meta_charset_and_xml_encoding_hints_decode_legacy_pages`
- `multilingual_legacy_encodings_shift_jis_gb18030_windows1251_decode_cleanly`
- `wrong_declared_charset_falls_back_to_statistical_detector`
- `utf16_without_bom_decodes_while_binary_nuls_remain_rejected`
- `malformed_and_random_bytes_never_panic_and_reject_binary`

### Wave 3 — Schema v13 persistence and targeted `U+FFFD` backfill

- [x] S3.1 Add schema v12 → v13 migration in `crates/seeky-store/src/schema.rs` (`ALTER TABLE files ADD COLUMN lossy_replacements INTEGER NOT NULL DEFAULT 0`), persist `lossy_replacements` on file commit (`writer.rs`), and add a bounded query returning indexed text-class files whose passages contain `\u{FFFD}` or have `lossy_replacements > 0`.
- [x] S3.2 Wire one-time startup backfill (`scheduler.reenqueue_encoding_candidates`) in `crates/seeky-engine`, gated by `store_meta['encoding_backfill_v1']`, so existing databases automatically re-extract previously corrupted text/TeX/HTML/code files once without touching PDFs, Office docs, images, or clean UTF-8 files.
- [x] S3.3 Verify full workspace green suite (`cargo test --workspace`, `cargo clippy`, `cargo deny check`, `spec_tests.py --check`, `CHANGELOG.md` entry) and record release binary size delta.

**Acceptance:** Upgrading a v12 database containing a Windows-1252 `.tex` file previously indexed with `` automatically re-enqueues and re-indexes it on engine start; searching for `"Física"` or `"Brasília"` immediately finds the document with clean snippets; restarting a second time performs zero backfill work.
**Tests (written first, SPEC-0006-R57 / SPEC-0008-R32):**
- `schema_v12_migrates_cleanly_to_v13_and_is_idempotent`
- `file_commit_persists_lossy_replacements_count`
- `encoding_backfill_reenqueues_only_text_files_with_replacement_chars_once`
- `upgraded_engine_repairs_previously_corrupted_latin1_tex_file_for_search`

## Affected files and modules

- `Cargo.toml`, `Cargo.lock`, `deny.toml` (workspace deps: `encoding_rs`, `chardetng`, restricted to `seeky-extract`).
- `crates/seeky-extract/Cargo.toml`, `crates/seeky-extract/src/read.rs`, `crates/seeky-extract/src/formats/{text,html,markdown,code,mail,rtf}.rs`.
- `crates/seeky-store/src/schema.rs`, `crates/seeky-store/src/writer.rs`, `crates/seeky-store/src/db.rs`, `crates/seeky-store/src/reader.rs`.
- `crates/seeky-engine/src/indexing/scheduler.rs`, `crates/seeky-engine/src/engine.rs`.
- `docs/adr/0087-*.md`, `docs/adr/README.md`, `docs/specs/SPEC-0008-document-extraction.md`, `docs/specs/SPEC-0006-storage-index-backends-and-generations.md`, `docs/specs/README.md`, `CHANGELOG.md`.

**Public contracts changed (§4.2):**
- SQLite schema v12 → v13 (additive column `files.lossy_replacements INTEGER NOT NULL DEFAULT 0` + `store_meta` key `encoding_backfill_v1`); fully forward-compatible with existing v12 databases.
- No Tauri command, IPC payload, settings key, or UI contract changes.

## Risks and rollback

| Risk | How it shows | Mitigation / Rollback |
|---|---|---|
| False-positive encoding guess on very short ambiguous files (< 20 bytes) | Wrong diacritic on a 1-word legacy file | Format hints run first; `chardetng` defaults to `windows-1252` on ambiguous Western bytes; valid UTF-8 never enters `chardetng`. |
| Binary file misclassified as single-byte text (because every byte `0x00..0xFF` maps in Windows-1252) | Binary blob indexed as garbage | Keep NUL ratio gate (`> 2%`) before decoding AND keep decoded control-character gate (`> 2%`, counting C0 + C1 controls) after decoding, plus property tests on random binary payloads. |
| Startup backfill slow on huge libraries (100k+ files) | Noticeable startup delay on first launch after upgrade | Run backfill asynchronously on the background indexing worker (never blocking search or UI startup), filter strictly by `file_class` in SQL before decompressing passages, and short-circuit on the first `\u{FFFD}` per file. |
| Rollback | Need to revert decoding or backfill | Revert the `read.rs` wave commits; the additive `lossy_replacements` column with `DEFAULT 0` is harmless to older code reading `files`. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should `encoding_backfill_v1` run synchronously on `Engine::open` or asynchronously on the scheduler startup task? | A: Synchronous during `open`; B: Async on background indexer thread | **B (async)** so startup latency (S* budget) stays unaffected even on 100k-file databases. | S3.2 |

## Decisions

### D1 — Async background backfill for `encoding_backfill_v1` (2026-12-08)

- By: maintainer
- Options: Synchronous during `Engine::open`; Asynchronous on background indexer worker
- Chosen: Asynchronous on background indexer worker, so startup latency (S* budget) stays unaffected on large libraries while still repairing all previously corrupted text-class files once.
- Revert: Move call into `Engine::open` if synchronous repair before first search is ever required.

### D2 — Requirement ID numbering resolution (2026-12-08)

- By: antigravity-encoding
- Conflict: The plan draft named `SPEC-0008-R32` and `SPEC-0006-R57`, which were already assigned on `main` (`SPEC-0008-R32`/`R33` by ADR-0077/ADR-0078; `SPEC-0006-R57` by ADR-0083/ADR-0086).
- Chosen: Assigned the next unused IDs `SPEC-0008-R34` and `SPEC-0006-R58` so no existing requirement ID is collided with or renumbered.
- Revert: N/A (IDs are append-only per `docs/specs/README.md` rule 3).

## Log

- 2026-12-08 — antigravity — plan drafted following maintainer report of `U+FFFD` corruption on Windows-1252 `.tex` files and approval of SOTA encoding detection + `lossy_replacements > 0` backfill.
- 2026-12-08 — maintainer — plan approved (including D1 async backfill); ready for implementation on `plan/2026-12-08-text-encoding-detection-and-backfill`.
- 2026-12-08 — antigravity-encoding — S1.1 complete: wrote `docs/adr/0087-text-encoding-detection-and-backfill.md`, amended `SPEC-0008` (R7 + R34, v0.20) and `SPEC-0006` (R58 + schema step 13, v0.17), updated ADR/spec indexes, recorded D2 numbering resolution.
- 2026-12-08 — antigravity-encoding — S1.2 complete: added `chardetng = "0.1.17"` and pinned existing `encoding_rs = "0.8.44"` in workspace `Cargo.toml`, `crates/seeky-extract/Cargo.toml`, and `deny.toml` (zero duplicate versions; `cargo deny check` green).
- 2026-12-08 — antigravity-encoding — S2.1 complete: implemented layered decoding (`EncodingHint`, BOMs, UTF-16-without-BOM probe, UTF-8 fast path, HTML/XML/LaTeX/coding-cookie header probes, `chardetng` + `encoding_rs` fallback with hint validation, and binary control gate) in `crates/seeky-extract/src/read.rs` with all 8 `SPEC-0008-R34` tests passing.
- 2026-12-08 — antigravity-encoding — S2.2 complete: wired `EncodingHint` (`Latex`, `Xml`, `Html`, `Code`) through `formats/text.rs`, `formats/html.rs`, `formats/code.rs`, and `extract.rs` (`markdown.rs`, `mail.rs`, `rtf.rs` route through `read_text` → `decode_with_hint`), marked `SPEC-0008-R34` Implemented.
- 2026-12-08 — antigravity-encoding — S2.3 complete: added 1 MiB decode regression test + release microbenchmark (`decode_latency_microbenchmark`, 25-run mean on 1 MiB: `utf8_fast_path=1.271 ms`, `win1252_latex_hint=1.318 ms`, `win1252_chardetng=4.942 ms`).
- 2026-12-08 — antigravity-encoding — S3.1 complete: added schema v12 → v13 migration (`files.lossy_replacements`), persisted `lossy_replacements` on `CommitFile`, added `encoding_backfill_needed`/`encoding_backfill_candidates`/`MarkEncodingBackfillDone`, with `schema_v12_migrates_cleanly_to_v13_and_is_idempotent` and `file_commit_persists_lossy_replacements_count` passing.
- 2026-12-08 — antigravity-encoding — S3.2 complete: wired async startup backfill (`Scheduler::reenqueue_encoding_candidates`, `WriteCommand::PrepareEncodingBackfill`, fast-lane `lossy_replacements > 0` replay-guard bypass), marked `SPEC-0006-R58` Implemented, and verified `encoding_backfill_reenqueues_only_text_files_with_replacement_chars_once` + `upgraded_engine_repairs_previously_corrupted_latin1_tex_file_for_search`.
- 2026-12-08 — antigravity-encoding — S3.3 complete: added `CHANGELOG.md` entry; full hardware-free verification suite green (`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check` 1519/1519 enforced, `plan_status.py --check` 37/37 clean); `encoding_rs` was already in `Cargo.lock` via `calamine` so only `chardetng 0.1.17` was newly added (~150 KiB tables). Plan marked `done`.
