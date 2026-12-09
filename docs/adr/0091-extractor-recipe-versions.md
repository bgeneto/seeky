# ADR-0091 — Extractor recipe versions: re-extract a format's files once when its output changes

- **Status:** Accepted (maintainer approval, 2026-12-09, plan `2026-12-08-extractor-recipe-versions`)
- **Date:** 2026-12-09
- **Related:** SPEC-0006 (schema v14, R59), SPEC-0007 (R10, R27, R62), SPEC-0008 (R10, R13, R36); ADR-0058 (partial coverage), ADR-0069 (chunking key), ADR-0081 and ADR-0087 (one-off backfills), ADR-0090 (short-document floor)

## Context

An extractor fix changes the text Seeky stores for files that did not change on disk. Commit `e552dfec` restored the space between differently formatted runs in DOCX, PPTX and ODT: 0.7.3 stored `Quarterly Revenue` as `QuarterlyRevenue`, so `revenue` missed the file. Nothing re-extracts such files today. The reconcile and the fast-lane replay guard skip every file whose signature is unchanged (SPEC-0007-R27, R10), no row records which extractor produced its text, and `TEXT_INPUT_RECIPE_VERSION` versions only the embedding input. Each fix so far needed its own one-off backfill (ADR-0081, ADR-0087, ADR-0090), each with new store code, a meta key and an ADR. That does not scale, and it serves P4 (performance-first) poorly when the alternative is "reindex everything".

## Decision

1. **Recipe version per format.** `seeky-extract` declares `recipe_version(DocumentFormat) -> u32` in one exhaustive `match` (no wildcard arm) and exposes it through `ExtractionService::recipe_version(format) -> Option<u32>` (`None` when this build cannot extract the format, such as PDF without PDFium). Version 1 of every format means "the output of 0.7.3 and earlier builds".
2. **The bump rule.** A change that alters any part of `ExtractedDocument` for unchanged input (text, blocks and spans, locators, language, partial/coverage, or the skip outcome) bumps every affected format, including changes in shared helpers and dependency upgrades that change output. A recipe-pin test hashes each format's fixture output and fails when the output changes without a bump.
3. **Per-file stamp.** Every fast-lane commit, skip rows included, stores `files.extract_format` (the content-detected `DocumentFormat::label()`) and `files.extract_version`. NULL means version 1 (rows written before schema v14).
4. **Stale rule.** A file whose stamp is lower than the current version of its format is treated as changed by the replay guard, like partial coverage. A stale partial file restarts at offset 0, so one file's passages never mix two recipes. Staleness compares with `<`: a row stamped by a newer build is not stale for an older one. SPEC-0008-R10/R13 hold: a re-extraction that ends in a skip or covers less keeps the stored version and its old stamp.
5. **Per-root sweep.** After each root reconcile that found the root available, the engine compares `roots.extract_recipes` (the canonical JSON table the root was last swept against) with the build's table. When they differ, it enqueues the root's stale rows as fast-lane jobs with the persisted trigger `ExtractorUpgrade`, then writes the root's stamp. An unavailable root keeps its old stamp and is swept when it returns. The steady state costs one row read per root.
6. **Priority.** `ExtractorUpgrade` is band 5 with an aging floor of band 4: it never outranks watcher, reconcile or user work, and the lanes yield to queries as for any job.
7. **Initial table.** `docx`, `pptx`, `odt` = 2 (`e552dfec`; `pptx` also `ba7eb5fb`, which stops indexing slide-number and date placeholders). Every other format = 1. `ods` and `odp` stay at 1: they are new in this release, so released installs hold no rows of them.
8. **Not covered.** Chunking (the chunking key, ADR-0069), the embedding input (`TEXT_INPUT_RECIPE_VERSION`), OCR text (SPEC-0009 per-page provenance), and engine-side `prepare_file` changes (targeted backfills such as ADR-0090). A PDF bump is allowed but must weigh its OCR cost in its own plan first.

## Consequences

- A released install re-extracts its `.docx`, `.pptx` and `.odt` files once after upgrading, in the background, and nothing else. Unchanged passages reuse cached vectors, so the semantic cost is limited to passages whose text changed.
- Future extractor fixes need a one-line version bump, not a new backfill.
- Forbidden: changing an extractor's output for unchanged input without bumping the format; lowering a version except as a deliberate kill switch in a patch release; comparing stamps with `!=`.
- Schema v14 adds nullable columns and an index. Once a build with them ships, they stay (lowering the schema would make every v14 database "too new").

## Alternatives considered

| Option | Why not chosen |
|---|---|
| A one-off backfill per fix | New store code, a meta key, a writer command and an ADR every time; records nothing about what produced a row. |
| One global extractor version | A DOCX fix would re-extract every PDF and text file. |
| A version per extractor struct | Extractor identities are not persisted; shared helpers cut across extractors. `DocumentFormat::label()` is already a stable persisted key. |
| Bump `TEXT_INPUT_RECIPE_VERSION` or the chunking key | Rebuilds the generation and re-embeds everything, yet re-extracts nothing. |
| Compare recipes inside the reconcile walk | A walk re-checks every file at every open; a query is cheaper and stays off the I4 path. |
| A global `store_meta` fingerprint | A root offline at upgrade time would never be swept. |
| "Reindex all" in release notes | Costly, and puts an engine defect on the user. |

## Evidence

Plan [`2026-12-08-extractor-recipe-versions`](../plans/2026-12-08-extractor-recipe-versions/plan.md): the reproduction and the audit of extractor commits since `v0.7.3`. Its Wave 5 microbenchmarks measure the sweep query and the steady-state check.
