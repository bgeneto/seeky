# MHTML and MHTM Extraction under `DocumentFormat::Html`

- **Status:** done
- **Owner:** antigravity
- **Approved:** maintainer + delegated reviewer (`llm:gemini@revision-unavailable`, 2026-12-08, ADR-0029)
- **Updated:** 2026-12-08
- **Branch:** `plan/mhtml-extraction`
- **Records:** SPEC-0008 (v0.19 — Appendix A/B, R2)

## Current state

- **Next:** none — all waves and steps (`S1.1`–`S3.2`) are complete and verified; ready for PR review and merge into `main` (shared-file updates for `CHANGELOG.md` and `docs/specs/README.md` are proposed in the PR description per AGENTS.md §4.6).
- **Work in progress:** none.
- **Verify before continuing:** `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo deny check && python tools/spec-tests/spec_tests.py --check && python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:**
  - `SPEC-0008` v0.19 is Accepted (`llm:gemini@revision-unavailable`, 2026-12-08, ADR-0029).
  - Wave gates: `budgets: none` (no S*/I*/R*/D*/O*/V*/Q* benchmark budgets affected across Waves 1–3).
  - Authoritative extension list in `crates/seeky-core/src/extraction.rs` is `SUPPORTED_EXTENSIONS`.
  - Check each MIME part's `Content-Type` and `Content-Disposition` **before** calling transfer decoding so non-HTML resources (`image/*`, `text/css`, `font/*`, `application/*`) are skipped with zero base64 decoding allocations (P4).
  - Keep the existing `DocumentFormat::Html` 32 MiB (`33_554_432` bytes) cap; oversized `.mhtml`/`.mhtm` files are skipped with `ExtractError::TooLarge` before reading past metadata (maintainer preference).
  - No new crate dependencies are needed.

## Context and goal

`.mhtml` and `.mhtm` files (single-file web page archives saved by Chromium-based browsers and legacy IE/Edge) are currently absent from the authoritative extension table in `crates/seeky-core/src/extraction.rs` (`EXTENSIONS`) and `docs/specs/SPEC-0008-document-extraction.md` (Appendix A). As a result, the indexer ignores them completely (SPEC-0007-R40).

Simply aliasing `mhtml`/`mhtm` to `DocumentFormat::Html` without MIME unwrapping in `HtmlExtractor` (`crates/seeky-extract/src/formats/html.rs`) would corrupt the index:
1. MIME headers (`From: <Saved by Blink>`, `Snapshot-Content-Location`, boundaries) and base64-encoded images, stylesheets, and fonts would be indexed as visible paragraph text.
2. `quoted-printable` HTML bodies (`=3D`, `=C3=A3`, soft line breaks `=\r\n`) would not be decoded, breaking Portuguese/multilingual diacritics and HTML tags.

**Goal:** Index `.mhtml` and `.mhtm` files cleanly as `DocumentFormat::Html` under the existing 32 MiB size cap, extracting only the decoded visible HTML text (and `Subject` title fallback) while skipping binary/CSS/JS subresources without decoding them and never leaking MIME or base64 noise into the index.

## Scope and non-scope

- **In scope:**
  - Registering `mhtml` and `mhtm` under `DocumentFormat::Html` (`FileClass::Document`) in `seeky-core` and `SPEC-0008` Appendix A/B.
  - Extracting shared, zero-dependency MIME parsing and transfer/charset decoding helpers (`crates/seeky-extract/src/formats/mime.rs`) reused by both `mail.rs` and `html.rs`.
  - Unwrapping RFC 2557 MHTML envelopes inside `HtmlExtractor`, skipping non-HTML subresources before transfer decoding, decoding `quoted-printable` / `base64` + UTF-8 / ISO-8859-1 / Windows-1252, and feeding the HTML into `build_html`.
  - Returning `ExtractError::TooLarge` for files > 32 MiB (existing `Html` cap) and `ExtractError::Malformed` for broken/truncated MHTML envelopes without panicking.
  - Unit, golden, malformed-input, and end-to-end indexing/search wiring tests.
- **Not in scope:**
  - Raising the 32 MiB cap for `Html` or adding a separate `DocumentFormat::Mhtml` variant.
  - OCR on images embedded inside `.mhtml` files.
  - Rendering `.mhtml` pages visually in the preview pane (covered separately by `2026-12-06-preview-rendering-and-highlights` if ever scoped).
  - Desktop UI or `formatBadge.ts` changes: `.mhtml`/`.mhtm` stay under the `HTML` format family with the `neutral` badge tone, and the result-row pill renders the uppercase file extension (`MHTML`/`MHTM`, matching `HTM`/`XHTML`/`SHTML` per `SPEC-0014-R87`).
  - Adding any new third-party Rust or JS dependency.

## Approach and rejected alternatives

### Chosen approach
1. **Reuse `DocumentFormat::Html`:** Map `mhtml` and `mhtm` to `DocumentFormat::Html` in `seeky-core/src/extraction.rs` and `SPEC-0008` Appendix A. This preserves the existing 32 MiB cap (`ExtractLimits::for_format`), requires no SQLite schema or `DocumentFormat` enum change, keeps Settings › Supported formats grouped under `HTML`, and inherits the `neutral` badge tone.
2. **Extract shared MIME helpers (`seeky-extract/src/formats/mime.rs`):** Move `split_headers`, `header_value`, `boundary_of`, `split_parts`, and transfer decoders out of `mail.rs` into `mime.rs`. Upgrade transfer decoding to produce raw `Vec<u8>` first (`decode_base64_bytes`, `decode_quoted_printable_bytes`), then decode bytes according to the part's `charset` (UTF-8 default; ISO-8859-1 / Latin-1 / Windows-1252 byte mapping) before constructing a `String` so non-UTF-8 Portuguese/European pages decode without U+FFFD corruption (P5).
3. **MHTML detection and unwrapping in `HtmlExtractor`:**
   - Read the file through `read_text` (enforcing the 32 MiB cap before reading and rejecting raw binary files).
   - Detect an MHTML envelope when `split_headers` succeeds and either:
     - `Content-Type` starts with `multipart/` (e.g., `multipart/related`, `multipart/mixed`) with a non-empty `boundary`, or
     - `MIME-Version` is present alongside `Content-Type: text/html` (or `application/xhtml+xml`).
   - If the file has a `.mhtml` or `.mhtm` extension but fails MIME detection and does not look like plain HTML (e.g., truncated headers or garbage without HTML markup), return `ExtractError::Malformed { format: DocumentFormat::Html, stage: ParseStage::Parse }`.
   - For `multipart/*`, iterate parts and inspect each part's `Content-Type` and `Content-Disposition` **before** calling transfer decoding:
     - Skip any non-HTML part (`image/*`, `text/css`, `font/*`, `application/javascript`, etc.) and any `Content-Disposition: attachment` part without decoding its body.
     - Collect `text/html` and `application/xhtml+xml` parts (recursing into nested `multipart/*` with a small depth bound, e.g., 4). If the root `Content-Type` specifies a `start` `Content-ID`, process that part first, followed by remaining HTML parts (such as saved iframes) in document order.
     - If zero HTML parts are found in a `multipart/*` MHTML envelope, return `ExtractError::Malformed`.
   - Pass each decoded HTML part to `build_html`. If no `BlockKind::Title` was emitted by `<title>` and the envelope has a non-empty `Subject` header, emit the decoded `Subject` (handling basic RFC 2047 `=?utf-8?Q?...?=` / `=?utf-8?B?...?=` words or plain text) as `BlockKind::Title`. Never emit `From: <Saved by Blink>`, `Date`, or `Snapshot-Content-Location`.
   - Preserve `image_only` detection when HTML parts contain zero visible text blocks.

### Rejected alternatives
- **Alias `mhtml`/`mhtm` to `HtmlExtractor` with no MIME parsing:** Rejected because MIME headers, boundaries, and base64 assets would flood the lexical/semantic index and `quoted-printable` text would be garbled.
- **Route `mhtml`/`mhtm` to `MailExtractor` (`DocumentFormat::Eml`):** Rejected because `MailExtractor` emits `From`/`Date` as `MessageHeader` (leaking `From: <Saved by Blink>`), stops after the first text part (missing saved iframes and ignoring `start` Content-ID), decodes transfer encodings before checking `part_type` (wasting CPU/RAM on base64 images), and would classify web archives as email with a 256 MiB cap.
- **Introduce a new `DocumentFormat::Mhtml` variant:** Rejected because the user wants `.mhtml`/`.mhtm` under the existing 32 MiB cap and HTML format family without public-contract enum churn across `seeky-core`, `seeky-store`, and `apps/desktop`.
- **Add an external MIME crate (e.g., `mail-parser`):** Rejected because `seeky-extract` already implements the required MIME primitives in `mail.rs`; reusing and hardening them adds zero dependencies and zero binary-size/license overhead.

### Spec/ADR impact
- `docs/specs/SPEC-0008-document-extraction.md` (v0.19): additive amendment to Appendix A (`mhtml` `mhtm` -> `Html`) and Appendix B (`Html` row notes RFC 2557 MHTML MIME unwrapping). Reviewed under ADR-0029 before implementation merges.
- `docs/specs/SPEC-0014-desktop-experience.md` (R87): unchanged — result rows display the uppercase file extension (`MHTML`/`MHTM`) with the `neutral` tone of the HTML family (same as `HTM`/`XHTML`/`SHTML`), and Settings › Supported formats continues grouping them under `HTML`.

## Waves

### Wave 1 — Spec amendment and shared MIME helpers

- [x] S1.1 Amend `docs/specs/SPEC-0008-document-extraction.md` (v0.19) to add `mhtml` and `mhtm` to Appendix A (`Document` -> `Html`) and document MHTML MIME unwrapping in Appendix B; get the spec amendment accepted (ADR-0029).
- [x] S1.2 Extract shared MIME header/boundary/transfer/charset helpers from `crates/seeky-extract/src/formats/mail.rs` into `crates/seeky-extract/src/formats/mime.rs` with byte-level `quoted-printable`/`base64` decoding before charset conversion; keep `mail.rs` behavior and tests green.

**Acceptance:** `SPEC-0008` v0.19 is accepted; `mail.rs` delegates MIME primitives to `mime.rs` with zero behavioral regressions; Latin-1/Windows-1252 `quoted-printable` bytes decode accurately to UTF-8.
**Tests:** existing `seeky-extract` mail suite plus unit tests in `mime.rs`: `quoted_printable_utf8_and_latin1_decode_cleanly`, `base64_decodes_to_bytes_before_charset`, `boundary_parser_handles_quoted_and_unquoted_params`.

### Wave 2 — Extension registration and MHTML extraction in `HtmlExtractor`

- [x] S2.1 Register `mhtml` and `mhtm` under `DocumentFormat::Html` (`FileClass::Document`) in `crates/seeky-core/src/extraction.rs` and add extension/limit tests.
- [x] S2.2 Implement RFC 2557 MHTML detection and unwrapping in `crates/seeky-extract/src/formats/html.rs` (skipping non-HTML parts before decoding, `start` Content-ID ordering, `Subject` title fallback, `Malformed` on broken/HTML-less MHTML, `ImageOnly` on textless HTML, 32 MiB cap via `read_text`).

**Acceptance:** `.mhtml` and `.mhtm` classify as `DocumentFormat::Html` with the 32 MiB cap; Chrome/Edge-style `multipart/related` MHTML extracts clean structured blocks (headings, paragraphs, lists, tables, title) with zero MIME header or base64 leakage; malformed/truncated/oversized MHTML returns typed errors without panicking.
**Tests:** unit tests in `seeky-core` (`mhtml_and_mhtm_classify_as_html_with_32mib_cap`) and `seeky-extract` (`mhtml_extracts_quoted_printable_html_and_skips_base64_assets`, `mhtml_respects_start_content_id_and_extracts_iframe_html`, `mhtml_falls_back_to_subject_when_title_missing`, `mhtml_never_leaks_blink_from_header_or_boundaries`, `mhtml_malformed_or_missing_html_part_returns_malformed`, `mhtml_image_only_html_marks_image_only`, `mhtml_over_32mib_cap_returns_too_large`).

### Wave 3 — Golden fixtures, engine wiring, and closeout

- [x] S3.1 Add MHTML golden and malformed-input tests in `crates/seeky-extract/tests/format_goldens.rs` and `crates/seeky-extract/tests/malformed_inputs.rs` (SPEC-0008-R1, R2, R4), including a Portuguese/English `quoted-printable` + embedded base64 asset fixture.
- [x] S3.2 Add end-to-end `.mhtml` and `.mhtm` discovery/indexing/search tests in `crates/seeky-engine/tests/extraction_wiring.rs` (plus an oversized-file skip test) and propose the `CHANGELOG.md` `Unreleased` entry.

**Acceptance:** Full hardware-free verification suite (`cargo fmt --check`, `cargo clippy` with and without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`) is green; `.mhtml` and `.mhtm` files are discovered, extracted, indexed, and returned by search end-to-end.
**Tests:** `format_goldens::mhtml_extracts_structured_blocks_without_mime_noise` (SPEC-0008-R1, R2), `malformed_inputs` MHTML cases (SPEC-0008-R4), `extraction_wiring` `.mhtml`/`.mhtm` fixture cases.

## Affected files and modules

- `docs/specs/SPEC-0008-document-extraction.md` (v0.19 Appendix A/B amendment)
- `crates/seeky-core/src/extraction.rs` (`EXTENSIONS` table + unit tests)
- `crates/seeky-extract/src/formats/mod.rs` (register `mime` module)
- `crates/seeky-extract/src/formats/mime.rs` (new shared internal module)
- `crates/seeky-extract/src/formats/mail.rs` (delegate MIME primitives to `mime.rs`)
- `crates/seeky-extract/src/formats/html.rs` (MHTML envelope detection + unwrapping)
- `crates/seeky-extract/tests/format_goldens.rs`
- `crates/seeky-extract/tests/malformed_inputs.rs`
- `crates/seeky-engine/tests/extraction_wiring.rs`
- `crates/seeky-engine/tests/fixtures/formats/` (small synthetic `.mhtml` fixture)
- Shared files proposed in PR description on merge (AGENTS.md §4.6): `CHANGELOG.md`, `docs/specs/README.md`.

**Public contracts (AGENTS.md §4.2):**
- `seeky-core::EXTENSIONS` adds `mhtml` and `mhtm` mapped to existing `DocumentFormat::Html` (additive; no existing extension, enum variant, SQLite schema, Tauri command, or persisted format changes).

## Risks and rollback

- **Risk: False-positive MHTML detection on plain HTML files.** A plain HTML file starting with text like `Key: Value\n\n<html>` could be mistaken for MIME headers. *Mitigation:* require `Content-Type: multipart/...` with a non-empty `boundary` parameter, or both `MIME-Version` and `Content-Type: text/html` / `application/xhtml+xml`. Plain HTML never satisfies either condition.
- **Risk: Performance regression on large MHTML files with many base64 images.** *Mitigation:* check `part_type` before calling `decode_base64_bytes`/`decode_quoted_printable_bytes`, so binary parts are skipped in a single slice scan with zero allocations; files > 32 MiB are rejected before reading via `read_text`.
- **Risk: Malformed or deeply nested multipart envelopes (fuzz/DoS).** *Mitigation:* bound multipart recursion depth (max 4), cap part count/iteration against `limits.max_chars`, check `cancel.is_cancelled()` per part, and exercise the existing `html` fuzz target with MHTML inputs.
- **Rollback:** Revert the `mhtml`/`mhtm` entries in `EXTENSIONS` and the MHTML branch in `html.rs`; no database migration or settings rollback is required.

## Open questions

None.

## Decisions

### D2 — Keep `SPEC-0014-R87` result-row pill behavior (`MHTML`/`MHTM` with `neutral` HTML family tone) (2026-12-08)

- By: maintainer
- Options: (A) Keep `SPEC-0014-R87` and `formatBadge.ts` unchanged so result rows show the uppercase extension (`MHTML`/`MHTM`) with the `neutral` tone (same as `HTM`/`XHTML`/`SHTML`), while the engine and Settings group them under `HTML`; (B) Override `formatBadge.ts` and amend `SPEC-0014-R87` to display the literal label `HTML`.
- Chosen: (A), because keeping the HTML format family and `neutral` badge tone while displaying the actual extension (`MHTML`/`MHTM`) matches `HTM`/`XHTML`/`SHTML` and requires zero UI changes.
- Revert: Add a label alias in `apps/desktop/src/search/formatBadge.ts` and amend `SPEC-0014-R87`.

### D1 — Reuse `DocumentFormat::Html` and keep the 32 MiB cap (2026-12-08)

- By: maintainer
- Options: (A) Add `DocumentFormat::Mhtml` with a larger size cap; (B) Map `mhtml`/`mhtm` to `DocumentFormat::Html`, keep the existing 32 MiB cap (skipping larger files), and unwrap MIME inside `HtmlExtractor`.
- Chosen: (B), because oversized `.mhtml` archives can safely be ignored via `ExtractError::TooLarge` and reusing `DocumentFormat::Html` avoids enum/schema churn while keeping web archives grouped with HTML.
- Revert: Introduce `DocumentFormat::Mhtml` in a future additive plan if a separate cap or format identity is later needed.

## Log

- 2026-12-08 — antigravity — draft plan written at `docs/plans/2026-12-08-mhtml-extraction/plan.md`.
- 2026-12-08 — antigravity — recorded D2 (keep `SPEC-0014-R87` pill showing `MHTML`/`MHTM` with `neutral` HTML family tone; zero UI changes) and cleared Open Questions.
- 2026-12-08 — antigravity — plan approved (`llm:gemini@revision-unavailable`, ADR-0029) and `SPEC-0008` v0.19 accepted (`llm:gemini@revision-unavailable`, ADR-0029); completed S1.1 on `plan/mhtml-extraction` (`budgets: none`).
- 2026-12-08 — antigravity — extracted shared MIME helpers (`mime.rs`, byte-level QP/base64 + UTF-8/ISO-8859-1/Windows-1252 charset decoding) and wired `mail.rs` through them (`S1.2`; `seeky-extract` tests + workspace `clippy -D warnings` green).
- 2026-12-08 — antigravity — registered `mhtml` and `mhtm` in `SUPPORTED_EXTENSIONS` (`DocumentFormat::Html`, `FileClass::Document`, 32 MiB cap) with unit test `mhtml_and_mhtm_classify_as_html_with_32mib_cap` (`S2.1`; `seeky-core` + `seeky-extract` + `clippy` green).
- 2026-12-08 — antigravity — implemented RFC 2557 MHTML/MHTM envelope detection & unwrapping in `html.rs` + RFC 2047 header decoding in `mime.rs` with all 7 unit tests (`S2.2`; 180 unit tests + `seeky-extract` integration suites + workspace `clippy` green).
- 2026-12-08 — antigravity — added MHTML golden (`mhtml_extracts_structured_blocks_without_mime_noise`) and malformed/truncated tests (`malformed_mhtml_inputs_return_typed_errors_without_panicking`) (`S3.1`; `seeky-extract` + `clippy` green).
- 2026-12-08 — antigravity — completed `S3.2` (`archive.mhtml` fixture + `extraction_wiring` end-to-end search and oversized-skip tests) and verified the full AGENTS.md §5 hardware-free green suite (`cargo fmt --check`, `cargo clippy` with and without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, Python unit tests). Status set to `done`.
