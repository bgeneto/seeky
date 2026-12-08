# OpenDocument Spreadsheet (`.ods`) and Presentation (`.odp`) Extraction

- **Status:** done
- **Owner:** claude-opus-5-5
- **Approved:** maintainer, 2026-12-08
- **Updated:** 2026-12-08
- **Branch:** `plan/ods-and-odp-extraction`
- **Records:** SPEC-0008 (v0.21 — Appendix A/B, R2, R4, §2, §4.1, §5.1–§5.2, Q5); no ADR

## Current state

- **Next:** none — all waves (`S1.1`–`S4.3`) are implemented, committed, and verified green (full AGENTS.md §5 suite). The branch lands by PR against `main`; the merger adds nothing beyond this branch (the `CHANGELOG.md` entry is already in it).
- **Work in progress:** none.
- **Verify before continuing:** `python tools/plan-status/plan_status.py 2026-12-08-ods-and-odp-extraction`
- **Notes for the next agent:**
  - **Order matters.** Appendix A (`SUPPORTED_EXTENSIONS`) must not gain `ods`/`odp` until the extractors exist: `every_supported_format_has_an_extractor` (`crates/seeky-extract/src/registry.rs:350`), `fuzz_targets_cover_every_format_family` (`crates/seeky-extract/tests/fuzz_targets.rs:148`), and `assert_fixture_table_covers_appendix_a` (`crates/seeky-engine/tests/extraction_wiring.rs:265`) fail the moment a `Document` format is listed without an extractor, fuzz target, and engine wiring fixture. Add the enum variants (S1.2) and the extractors (S2.1, S3.1) first; list the extensions, fuzz targets/seeds, and engine wiring fixtures together in S4.1.
  - **The detection trap.** `zip_kind` (`crates/seeky-extract/src/detect.rs:102`) returns `Odt` for *any* ZIP that contains `content.xml`. Registering `ods`/`odp` without fixing it routes a spreadsheet or presentation into `OdtExtractor`, which flattens cells/slides into paragraphs — exactly the structure loss SPEC-0008 R2 forbids. S1.3 fixes detection before any extension is listed.
  - **No persisted format.** There is no `files.format` column; `DocumentFormat` appears in extraction stats, coverage, and `ExtractInput` only. The enum change is additive with no migration.
  - **SPEC-0008 version.** `origin/main` is at SPEC-0008 v0.20 (v0.19 added MHTML/MHTM; v0.20 added ADR-0087 layered text encoding detection), so this plan takes **v0.21** (D5).
  - **Locators stay as they are.** `.ods` uses `Locator::SheetCell { sheet, row, col: 0 }` and `.odp` uses `Locator::Slide`, both already consumed by the store, snippet engine, and preview (SPEC-0014 §4.18 already tones `ods`/`odp`). No `Locator` variant, schema, or UI badge change.

## Context and goal

`.ods` (OpenDocument Spreadsheet) and `.odp` (OpenDocument Presentation) are
not supported, deliberately, and the exclusion is enforced in code rather than
only described:

- Appendix A of SPEC-0008 says so: "`ods` and `odp` are out of v1 scope for the
  same reason (structure-aware ODF parsers are not selected yet). Adding them is
  an additive spec change." (`docs/specs/SPEC-0008-document-extraction.md:948`).
- `classify_extension("ods")` returning `None` is an asserted regression test
  (`crates/seeky-core/src/extraction.rs:1922`), and `SUPPORTED_EXTENSIONS` has no
  `ods`/`odp` entry, so the indexer never enqueues those files
  (SPEC-0007-R40; `docs/user/getting-started.md:125`).
- `DocumentFormat` has no `Ods`/`Odp` variant, and `SheetExtractor` covers only
  `Xlsx | Xls` (`crates/seeky-extract/src/formats/sheets.rs:25`).

`.odt` is already supported by a hand-written `content.xml` parser
(`OdtExtractor`, `crates/seeky-extract/src/formats/office.rs:202`), so Seeky
already opens ODF ZIP containers safely. What is missing is the structure-aware
reading of the other two ODF document classes: sheets and slides.

Naively listing the extensions would be worse than not supporting them:
`zip_kind` treats any `content.xml` container as ODT
(`crates/seeky-extract/src/detect.rs:132`), so an `.ods` or `.odp` would be
parsed by `OdtExtractor` and flattened into paragraphs, losing the sheet and
slide structure that locators, the heading path, and snippets depend on.

**Goal:** index `.ods` and `.odp` as first-class document formats with the same
contracts their OOXML siblings already meet — sheet rows and slide text as
structured blocks, sheet-cell and slide locators, atomic failure on a malformed
container, the 128 MiB office input cap, the shared ZIP decompression budget,
fuzz coverage, hardware-free goldens, and bilingual user documentation — without
a new dependency, a schema migration, or a change to any existing format's
output. Done means an `.ods`/`.odp` fixture is discovered, extracted, indexed,
and returned by search with a sheet-cell or slide locator, and every §5 check is
green.

## Scope and non-scope

- **In scope:**
  - Additive SPEC-0008 amendment: Appendix A entries, Appendix B rows, the
    §5.1/§5.2 rules, and the R2/R4 format lists.
  - `DocumentFormat::Ods` and `DocumentFormat::Odp` in `seeky-core`, with
    labels, the archive-container flag, and the 128 MiB office input cap.
  - Detection of ODF spreadsheets/presentations by `mimetype` (authoritative)
    and a bounded `content.xml` root-element probe as the fallback, so a
    mislabeled ODF file is never handed to the wrong parser (R3).
  - A hand-written ODF subset parser (`crates/seeky-extract/src/formats/odf.rs`)
    for both formats, built on the existing `xml` scanner and `zip_support`
    budget.
  - ODS: per-sheet level-1 heading, table header row as `TableCell`, one
    `SheetRow` per non-empty row, `SheetCell` locators, display text from
    `text:p` with `office:value` fallback, and bounded handling of
    `table:number-{columns,rows}-repeated`.
  - ODP: one `Slide` locator per `draw:page` in content order, title vs body
    frames, list items, inline tables, and speaker notes as `Caption` mapped
    to the referenced slide.
  - Registration, fuzz targets and seeds, core/extractor/golden/malformed tests,
    engine wiring tests, user docs (en + pt), and the Folders format labels
    (en + pt).
- **Not in scope:**
  - Charts, embedded objects, annotations/comments, form controls, macros,
    `styles.xml`, `meta.xml`, document thumbnails, and animations/transitions:
    ignored and counted, never emitted as text.
  - ODS formula source text (cached/displayed values only, matching XLSX).
  - Password-protected ODF: it is `Encrypted`; no password flow in 1.0.
  - Images inside documents, and OCR of them (SPEC-0009 owns OCR).
  - Hidden sheet/slide *marking*: hidden content is indexed, matching the
    current XLSX/PPTX behavior; the marker remains a pre-existing gap (D6).
  - An SDC corpus renderer for `.ods`/`.odp`, so the fidelity and smoke
    benchmark corpora are unchanged (a separate plan if benchmark coverage is
    wanted; see Q2).
  - Desktop preview rendering of ODF files, the result badge (`formatBadge.ts`
    and SPEC-0014 §4.18 already map `ods`/`odp`), and any indexing-exclusion
    default.
  - Legacy binary `.doc`/`.ppt`/`.xls` (only `.xls` is supported today) and any
    new third-party Rust or JS dependency.

## Approach and rejected alternatives

### Chosen approach

1. **New `DocumentFormat::Ods` / `DocumentFormat::Odp` variants** (additive serde
   labels `ods`/`odp`). The format identity is recorded in extraction stats,
   coverage, and health; labelling an `.ods` as `xlsx` would be a lie the user
   can see, and the parsers differ. No table entry is added until the extractors
   exist (see Current state).
2. **One hand-written ODF module, `formats/odf.rs`,** sharing the `xml` event
   scanner and `zip_support` open/read/budget helpers with `OdtExtractor`. Both
   formats read `content.xml` in body order, require the `mimetype` entry like
   `OdtExtractor` does (`office.rs:218`), fail atomically, and report
   `TooLarge`/`Malformed`/`Empty` through the existing variants.
3. **Detection is content-first, extension-second.** `zip_kind` maps the
   `mimetype` value to `Ods`/`Odp` (`application/vnd.oasis.opendocument.
   spreadsheet` / `.presentation`) and keeps `.text` -> `Odt`; when `mimetype`
   is absent it probes the first 4 KiB of `content.xml` for the
   `<office:spreadsheet>`, `<office:presentation>`, or `<office:text>` root and
   returns `None` when it cannot tell. A `None` result with a declared ODF
   extension becomes `Malformed` at the open stage (all three join
   `requires_signature`), never a silent fallback to `Odt`. A real ODT still
   detects as `Odt`; a renamed ODF file is extracted with the detected format
   or refused, per R3.
4. **ODS follows Appendix B's XLSX contract**, so the chunker, heading path,
   snippets, and locators need no change: `table:table` yields a level-1
   `Heading` carrying `table:name` (the sheet is the first heading-path
   element), row 0 yields `TableCell` blocks, later non-empty rows yield one
   `SheetRow` joined with `" | "`, and every block carries
   `SheetCell { sheet, row, col: 0 }` with a 1-based sheet index. Cell text is
   the `text:p` display text (falling back to the typed value attribute —
   `office:value`, `office:date-value`, `office:boolean-value`, or
   `office:string-value` — when `text:p` is empty), which is the cached value,
   never a formula. `text:s`, `text:tab`, and
   `text:line-break` are decoded as in `OdtExtractor`. `table:number-columns-
   repeated` and `table:number-rows-repeated` advance a bounded counter and are
   never materialized, so a filler row declaring a million repeats costs one
   row, and trailing empty filler is skipped.
5. **ODP follows Appendix B's PPTX contract**: `draw:page` elements in content
   order are slides, numbered 1..n among slides (handout pages are skipped);
   a text paragraph inside a `draw:frame` with `presentation:class="title"` is
   a `SlideTitle`, any other frame paragraph a `SlideBody`, list paragraphs a
   `ListItem`, and inline `table:table` cells `TableCell`. Notes pages
   (`presentation:class="notes"`) emit `Caption` blocks on the slide named by
   their `draw:page-thumbnail` page number, falling back to the notes page's
   ordinal when the thumbnail is absent. A deck with no text is `Empty` (see
   D4).
6. **Same safety envelope as the other containers**: 128 MiB hard input cap
   (`ExtractLimits::for_format` office arm), `is_archive_container()` true so a
   broken container is a hard typed error, the `zip_support` per-entry and total
   decompression budget, `CancelToken` checks per element, and the shared
   `Builder`/`max_chars`/deadline/memory path.

### Rejected alternatives

- **Alias `ods` -> `Xlsx` and `odp` -> `Pptx`.** `PptxExtractor` only reads
  `ppt/slides/slideN.xml` and would find nothing; `SheetExtractor` calls
  `open_workbook_auto`, which dispatches on the file extension, so an aliased
  `.ods` would parse but be reported, counted, and health-labelled as `xlsx`.
  Reusing a format enum for a different container also makes the Appendix B
  contract untestable.
- **Route ODS through `calamine` (it reads ODS).** It would work, but it
  bypasses Seeky's own `zip_support` decompression budget (the zip-bomb guard),
  makes `.ods` behave unlike its `.odt` sibling in audit and error terms, and
  still leaves ODP needing a hand-written parser. SPEC-0008 Q5 already commits
  to hand-written ODF subset parsers, and one module for both formats is
  simpler to review.
- **A new format crate or ODF dependency.** No dependency is needed; `zip`,
  the `xml` scanner, and the `Builder` already exist. A new crate needs a plan
  and an ADR (AGENTS.md §6), and a new dependency needs a license review
  (ADR-0022) for no benefit.
- **New `Locator` variants for sheets/slides.** `SheetCell` and `Slide` exist
  and are already stored, rendered, and preview-labelled; adding variants would
  be churn across `seeky-core`, `seeky-store`, and the shell.
- **Drop the `mimetype` requirement to accept bare `content.xml` archives.**
  `OdtExtractor` already requires it (`office.rs:218`); relaxing it here would
  let ambiguous containers through. The root probe covers the realistic case
  (a re-zipped ODF file) while keeping the refusal typed.

### Spec and ADR impact

- `docs/specs/SPEC-0008-document-extraction.md` (v0.21; v0.19 was MHTML and
  v0.20 was ADR-0087 encoding detection, D5): Appendix A adds `ods` -> `Ods` and
  `odp` -> `Odp` as `Document`; Appendix B adds the two rows; §2, §4.1, and §5.2
  add the formats and their block rules; §5.1 step 2 names the ODF mimetype
  values and the bounded root probe; R2 and R4 extend their format lists to
  ODS/ODP; Q5 records that the ODF subset parser now covers spreadsheets and
  presentations, still with no new dependency. `docs/specs/README.md` index row
  follows in the same commit.
- **No ADR.** The change adds two supported document formats; it adds no new
  dependency, default, budget, rule, or architectural boundary. The extractor
  seam already exists, and the closest precedent is SPEC-0008 v0.6, which added
  59 extensions by maintainer decision (D-0140) without an ADR. D1 records the
  call; a reviewer may still require an ADR.
- `SPEC-0014` is unchanged: §4.18 already tones `ods` (`success`) and `odp`
  (`warning`), and `apps/desktop/src/search/formatBadge.ts:20,24` already maps
  them. Only the Folders "Supported formats" copy changes (not a requirement).

## Waves

### Wave 1 — Spec amendment and core format plumbing

- [x] S1.1 Amend `docs/specs/SPEC-0008-document-extraction.md` to v0.21 per the "Spec and ADR impact" section (Appendix A/B, §2, §4.1, §5.1–§5.2, R2, R4, Q5, changelog, header status) and update `docs/specs/README.md`.
- [x] S1.2 Add `DocumentFormat::Ods` and `DocumentFormat::Odp` in `crates/seeky-core/src/extraction.rs`: variants, `label()` (`"ods"`, `"odp"`), `is_archive_container()` membership, and the office arm of `ExtractLimits::for_format` (134_217_728 bytes, 512 MiB memory). Add no Appendix A entry yet.
- [x] S1.3 Teach `crates/seeky-extract/src/detect.rs` the ODF subtypes: map the two `mimetype` values, add the bounded `content.xml` root probe for a missing `mimetype`, add `Ods`/`Odp` to `requires_signature`, and keep `Odt` detection for `<office:text>`.

**Acceptance:** the SPEC-0008 amendment is accepted; `cargo test -p seeky-core -p seeky-extract` is green; `classify_extension("ods")` is still `None` in this wave, so no file can reach a parser that does not exist yet; a `.ods`/`.odp` archive handed to `detect` returns the right format, and a `.ods` renamed to `.odt` is detected as `Ods` rather than parsed as text.
**Tests:** core `ods_and_odp_label_and_limits_match_office`, `ods_and_odp_are_archive_containers`; detect `ods_mimetype_is_recognised`, `odp_mimetype_is_recognised`, `odf_root_probe_distinguishes_text_spreadsheet_and_presentation`, `ods_without_mimetype_keeps_the_declared_format`, `ods_renamed_to_odt_is_detected_not_misparsed`, `odt_still_detects_as_text`; the existing `mislabeled_container_is_detected_or_refused_with_typed_error`.

### Wave 2 — ODS extraction

- [x] S2.1 Implement `OdsExtractor` in the new `crates/seeky-extract/src/formats/odf.rs` (registered in `formats/mod.rs` and `registry.rs`) with the Appendix B sheet contract and the bounded repeat handling; add module unit tests.

**Acceptance:** an `.ods` fixture yields a level-1 sheet heading, a header row of `TableCell` blocks, `SheetRow` blocks joined with `" | "`, and a `SheetCell` locator on every block; filler rows/columns declaring huge repeats are not materialized; a container without `content.xml`, with a non-spreadsheet root, or truncated is a typed `Malformed`/`TooLarge` with no panic; a spreadsheet with no text is `Empty`.
**Tests (in `odf.rs`):** `ods_sheets_become_heading_and_sheet_rows`, `ods_first_row_is_table_cells`, `ods_repeated_filler_rows_and_columns_are_not_materialised`, `ods_cells_read_display_text_and_value_fallback`, `ods_missing_content_xml_is_malformed_atomically`, `ods_wrong_root_is_malformed_atomically`, `ods_empty_document_is_empty`, `ods_cancel_stops_between_sheets`.

### Wave 3 — ODP extraction

- [x] S3.1 Implement `OdpExtractor` in `formats/odf.rs` (same module) with the Appendix B slide contract, speaker notes, and inline tables; add module unit tests.

**Acceptance:** an `.odp` fixture yields `SlideTitle` and `SlideBody` blocks with 1-based `Slide` locators in content order, list paragraphs as `ListItem`, inline table cells as `TableCell`, and notes as `Caption` blocks on the referenced slide (thumbnail page number, else ordinal), with no style, layout, or master-page attribute leaking into text; a textless deck is `Empty`; a malformed container is a typed error.
**Tests (in `odf.rs`):** `odp_pages_become_slides_with_title_and_body`, `odp_notes_become_captions_on_the_referenced_slide`, `odp_notes_fall_back_to_page_ordinal_without_a_thumbnail`, `odp_inline_table_cells_are_table_cells`, `odp_handout_page_is_skipped`, `odp_textless_deck_is_empty_not_image_only`, `odp_missing_content_xml_is_malformed_atomically`, `odp_frames_never_leak_style_or_layout_attributes`.

### Wave 4 — Classification, goldens, fuzzing, wiring, and docs

- [x] S4.1 Add `ods` and `odp` to `SUPPORTED_EXTENSIONS` (Appendix A, `FileClass::Document`), replace the `classify_extension("ods") == None` assertion with the positive mapping, add the classification/limit tests, update the `// formats:` line and `FORMATS` array of `fuzz/fuzz_targets/sheets.rs` (`Ods`) and `office.rs` (`Odp`), add one valid seed per new format, and add `budget.ods`/`deck.odp` fixtures to `crates/seeky-engine/tests/extraction_wiring.rs` (D7) so `assert_fixture_table_covers_appendix_a` stays green.
- [x] S4.2 Add `ods_golden` and `odp_golden` to `crates/seeky-extract/tests/format_goldens.rs` (inline ZIP fixtures, like `odt_golden`) and extend `crates/seeky-extract/tests/malformed_inputs.rs` with `Ods`/`Odp` in the broken-container loop and a wrong-root case.
- [x] S4.3 Add end-to-end ODS/ODP search and locator assertions to `crates/seeky-engine/tests/extraction_wiring.rs`, move `ods`/`odp` out of "Not supported" in `docs/user/getting-started.md` and `docs/user/pt/getting-started.md`, update the Folders labels in `apps/desktop/src/i18n/locales/{en,pt}.json` (`spreadsheets` -> `XLSX / XLS / ODS / CSV`, `presentations` -> `PPTX / ODP`), add the `CHANGELOG.md` entry, verify `docs/specs/README.md`, and close the plan (`Status: done`).

**Acceptance:** `.ods` and `.odp` classify as office documents with the 128 MiB cap; the registry coverage and fuzz-family tests pass with both new formats; goldens assert block kinds, spans, and locators; engine wiring proves discovery, indexing, and search for both; `npm run i18n:check`, `npm run format:check`, and the full §5 suite are green; the user docs list both formats in both languages.
**Tests:** core `ods_and_odp_classify_as_office_documents`, `ods_and_odp_share_the_office_size_cap`; goldens `format_goldens::ods_golden`, `format_goldens::odp_golden`; `malformed_inputs::broken_zip_container_is_a_hard_typed_error` (extended), `malformed_inputs::odf_wrong_root_is_malformed`; `extraction_wiring` `.ods`/`.odp` cases; `every_supported_format_has_an_extractor`; `fuzz_targets_cover_every_format_family`; `committed_seeds_produce_typed_outcomes`.

## Affected files and modules

- `docs/specs/SPEC-0008-document-extraction.md` (v0.21 amendment)
- `docs/specs/README.md` (SPEC-0008 v0.21 index row)
- `crates/seeky-core/src/extraction.rs` (enum, labels, archive flag, limits, Appendix A, tests)
- `crates/seeky-extract/src/formats/odf.rs` (new: ODS + ODP parsers)
- `crates/seeky-extract/src/formats/mod.rs` (module registration)
- `crates/seeky-extract/src/registry.rs` (extractor registration)
- `crates/seeky-extract/src/detect.rs` (ODF mimetype/root detection)
- `crates/seeky-extract/fuzz/fuzz_targets/{office.rs,sheets.rs}` and `fuzz/corpus/{office,sheets}/` (formats + seeds)
- `crates/seeky-extract/tests/{format_goldens.rs,malformed_inputs.rs}`
- `crates/seeky-engine/tests/extraction_wiring.rs` and `crates/seeky-engine/tests/fixtures/formats/{budget.ods,deck.odp}`
- `docs/user/getting-started.md`, `docs/user/pt/getting-started.md`
- `apps/desktop/src/i18n/locales/{en,pt}.json`
- `CHANGELOG.md` (Unreleased entry)

**Public contracts (AGENTS.md §4.2):**
- `DocumentFormat` gains two variants and two serde labels (`ods`, `odp`) — additive; `SUPPORTED_EXTENSIONS` gains two `Document` entries.
- No Tauri command, event, or channel payload changes; no SQLite schema or persisted enum change; no settings key changes. An existing install keeps loading unchanged settings and database, and `.ods`/`.odp` files are enqueued on the next scan/reconcile like any other newly supported extension.

## Risks and rollback

- **Risk: ODF repeat attributes as a decompression or CPU amplifier.** A single cell or row may declare a huge `table:number-*-repeated`. *Mitigation:* counters are bounded and no repeat is materialized; rows are emitted at most once; `max_chars`, the deadline, and the cancel token still apply; a test asserts the filler case.
- **Risk: a huge `content.xml`.** *Mitigation:* the existing `zip_support` per-entry/total budget and the 128 MiB hard cap run before decompression, exactly as for ODT.
- **Risk: detection regression for `.odt`.** A wrong root probe or mimetype mapping could reroute existing ODT files. *Mitigation:* `mimetype` stays authoritative; the probe runs only when it is absent; `odt_still_detects_as_text` and the whole ODT golden suite run unchanged.
- **Risk: notes mapped to the wrong slide.** Some editors omit `draw:page-thumbnail`. *Mitigation:* the thumbnail page number is authoritative, the ordinal is the documented fallback, and both paths are tested.
- **Risk: behavior diverges from the PPTX extractor.** Textless decks, hidden slides, and notes handling could drift. *Mitigation:* the plan deliberately mirrors the PPTX rules (including `Empty` on a textless deck) and records the two pre-existing PPTX gaps in Q1/D6 instead of quietly fixing one format only.
- **Rollback:** remove the two Appendix A entries first (the ingress filter then stops enqueuing them and a changed file is removed like a deletion, §5.1 step 4), then revert the enum, `detect`, and extractor commits. No migration or settings rollback is required; no existing passages change.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | **Textless decks: `Empty` or `ImageOnly`?** SPEC-0008-R8 says a "presentation of images" is `ImageOnly`, but `PptxExtractor` returns `Empty` today and this plan mirrors it to avoid a two-format divergence. | (A) Keep parity with PPTX (`Empty`) here and fix PPTX+ODP together later; (B) implement `ImageOnly` for ODP only now. | (A) parity now, follow-up plan for both. | No |
| Q2 | **Should `.ods`/`.odp` enter the benchmark corpora?** SPEC-0004 owns the SDC renderers; adding ODF renderers would let the fidelity and smoke gates cover them. | (A) Leave corpora unchanged (this plan); (B) add renderers under a SPEC-0004 plan. | (A) now; (B) as a separate plan if benchmark coverage is wanted, since extraction correctness is covered by goldens and wiring tests. | No |
| Q3 | **Does the maintainer want an ADR for adding document formats?** This plan argues the SPEC-0008 amendment is sufficient (D1) and cites the v0.6/D-0140 precedent. | (A) Spec amendment only; (B) an ADR recording the supported-format set as a governed list. | (A), unless the reviewer requires (B). | No |

No item needs the maintainer queue: the work needs no license decision, no new dependency, no money, no account, no secret, and no physical device.

## Decisions

### D1 — No new ADR; an additive SPEC-0008 amendment is enough (2026-12-08)

- By: plan author
- Options: (A) amend SPEC-0008 only; (B) write an ADR first for the supported-format set.
- Chosen: (A), because the change adds two formats through an existing extractor seam and changes no default, budget, rule, dependency, or boundary; SPEC-0008 v0.6 added 59 extensions by maintainer decision (D-0140) without an ADR, and Q5 already chose hand-written ODF subset parsers.
- Revert: plan an ADR that records the document-format list as a governed default, and cite it from this plan.

### D2 — New `DocumentFormat` variants instead of aliasing to `Xlsx`/`Pptx` (2026-12-08)

- By: plan author
- Options: (A) add `Ods`/`Odp`; (B) map the extensions onto `Xlsx`/`Pptx`.
- Chosen: (A), because the recorded format drives stats, coverage, and health, `PptxExtractor` cannot read an ODF package, and Appendix B's contract for each format must be assertable; the enum addition is additive with no persisted column or settings key.
- Revert: fold the formats into the OOXML variants in a later plan; that would change recorded formats and health labels, so it is a compatibility decision of its own.

### D3 — Hand-written ODF parser, not `calamine` for ODS (2026-12-08)

- By: plan author
- Options: (A) hand-written `formats/odf.rs` over `zip_support` + `xml`; (B) route `.ods` to `calamine` through `SheetExtractor`.
- Chosen: (A), because it keeps the decompression budget, the atomic-failure rule, and the error taxonomy identical to ODT, avoids a second behavior contract for one ODF family, and ODP needs a hand-written parser regardless.
- Revert: add ODS to `SheetExtractor::supports` and let `open_workbook_auto` dispatch; this would require documenting the weaker archive budget.

### D4 — Textless `.odp` mirrors `PptxExtractor` and returns `Empty` (2026-12-08)

- By: plan author
- Options: (A) parity with PPTX (`Empty`); (B) implement R8's `ImageOnly` for ODP now.
- Chosen: (A), because changing only the new format would leave two presentations with different typed reasons for the same situation; the R8/PPTX gap is recorded in Q1 and D6 for a follow-up that fixes both.
- Revert: implement `ImageOnly` in both extractors under a new plan that amends SPEC-0008's Appendix B notes.

### D5 — SPEC-0008 version is assigned at merge order -> v0.21 (2026-12-08)

- By: plan author (updated by antigravity during rebase audit)
- Options: (A) claim v0.20 now; (B) assign the next free version after rebasing onto `origin/main`.
- Chosen: (B) -> **v0.21**, because `2026-12-08-mhtml-extraction` took v0.19 and `2026-12-08-text-encoding-detection-and-backfill` (ADR-0087) took v0.20 on `origin/main`.
- Revert: none; the version line is corrected in any future rebase.

### D6 — Hidden sheets/slides are indexed but not marked (2026-12-08)

- By: plan author
- Options: (A) index hidden content without a marker (current XLSX/PPTX behavior); (B) add a marker for ODS/ODP only.
- Chosen: (A), because §5.2 already states hidden content is indexed and the marker is a pre-existing gap in both OOXML extractors; adding it only to the new formats would make Appendix B false for the old ones. A follow-up can add the marker to all four.
- Revert: add the marker to XLSX/PPTX/ODS/ODP together and amend §5.2.

### D7 — Add engine wiring fixtures in S4.1 alongside `SUPPORTED_EXTENSIONS` (2026-12-08)

- By: antigravity
- Options: (A) add `ods`/`odp` to `SUPPORTED_EXTENSIONS` in S4.1 and defer `extraction_wiring.rs` fixtures to S4.3; (B) add the `budget.ods`/`deck.odp` fixture table entries in S4.1 so `assert_fixture_table_covers_appendix_a` stays green on every commit, and add dedicated locator assertions in S4.3.
- Chosen: (B), because `crates/seeky-engine/tests/extraction_wiring.rs:265` fails `cargo test --workspace` whenever `supported_formats()` contains a `Document` format without a fixture entry, and AGENTS.md §9 requires every commit to be green.
- Revert: none; additive test organization only.

## Log

- 2026-12-08 — plan author — draft plan written at `docs/plans/2026-12-08-ods-and-odp-extraction/plan.md`.
- 2026-12-08 — antigravity — rebased onto `origin/main` (`0a66d3e7`), audited all paths/line numbers/spec versions (bumped SPEC-0008 target from v0.20 to v0.21 after v0.19 MHTML and v0.20 ADR-0087; updated `:948` and `:1922`; recorded D7 for `extraction_wiring` green-commit invariant), approved (`maintainer, 2026-12-08`), and moved status to `in progress`.
- 2026-12-08 — antigravity — S1.1: amended SPEC-0008 to v0.21 (Appendix A/B, §2, §4.1, §5.1–§5.2, R2, R4, Q5, changelog) and updated `docs/specs/README.md`.
- 2026-12-08 — antigravity — S1.2: added `DocumentFormat::Ods` and `DocumentFormat::Odp` (`label`, `is_archive_container`, office `ExtractLimits`) and unit tests in `seeky-core`.
- 2026-12-08 — antigravity — S1.3: implemented content-first ODF detection (`mimetype` + 4 KiB `content.xml` root probe, `requires_signature` for `Ods`/`Odp`) and 6 unit tests in `detect.rs`.
- 2026-12-08 — antigravity — S2.1: implemented `OdsExtractor` in `crates/seeky-extract/src/formats/odf.rs`, registered in `formats/mod.rs` and `registry.rs`, with all 8 unit tests passing.
- 2026-12-08 — antigravity — S3.1: implemented `OdpExtractor` in `crates/seeky-extract/src/formats/odf.rs`, registered in `formats/mod.rs` and `registry.rs`, with all 8 unit tests passing.
- 2026-12-08 — antigravity — S4.1: added `ods`/`odp` to `SUPPORTED_EXTENSIONS` with core classification/limit tests, updated `sheets.rs`/`office.rs` fuzz targets + valid seeds, and added `budget.ods`/`deck.odp` fixtures to `extraction_wiring.rs`.
- 2026-12-08 — antigravity — S4.2: added `ods_golden` and `odp_golden` in `format_goldens.rs` and extended `malformed_inputs.rs` with `Ods`/`Odp` broken-container and `odf_wrong_root_is_malformed` tests.
- 2026-12-08 — claude-opus-5-5 — resumed by claude-opus-5-5 at S4.3 (maintainer-authorized takeover from antigravity without the 24 h stale window). `plan_status` showed S4.3 ticked with no commit; the S4.3 work was complete but uncommitted in the worktree, so it was reviewed, verified, and committed here rather than reopened.
- 2026-12-08 — antigravity, claude-opus-5-5 — S4.3: extended `passages_preserve_extracted_locators_through_search_emissions` in `extraction_wiring.rs` with `.ods` (`sheet_cell`) and `.odp` (`slide`) search/locator cases, moved `ods`/`odp` into the supported table of `docs/user/{,pt/}getting-started.md` (the "Not supported" list also drops images, which standalone image OCR now covers), updated the Folders labels in `apps/desktop/src/i18n/locales/{en,pt}.json`, added the `CHANGELOG.md` entry, and confirmed `docs/specs/README.md` lists SPEC-0008 v0.21. Full §5 suite green (fmt, clippy with and without `hw-tests`, `cargo test --workspace`, `cargo deny`, spec-tests, plan checks, Python unit tests, Prettier, build, theme, i18n, frontend unit tests); plan closed (`Status: done`).
