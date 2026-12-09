# Extractor recipe versions: re-extract indexed files when an extractor's output changes

- **Status:** done
- **Owner:** unassigned
- **Approved:** maintainer, in chat, 2026-12-09 (taking the recommended answers to Q1–Q4; see D1)
- **Updated:** 2026-12-09
- **Branch:** `plan/2026-12-08-extractor-recipe-versions`
- **Records:** ADR-0091; SPEC-0006 amendment (new R59, schema step 14, v0.18); SPEC-0007 amendment (new R62, R10 and R27 wording, trigger `ExtractorUpgrade`, v0.22); SPEC-0008 amendment (new R36, v0.23; R35 and v0.22 belong to `2026-12-08-short-document-passages`, PR bgeneto/seeky#211)

## Current state

- **Next:** nothing: the plan is done. The PR waits for review and the maintainer's merge.
- **Work in progress:** none.
- **Verify before continuing:** `cargo test -p seeky-engine --test extractor_upgrade`; `python tools/spec-tests/spec_tests.py --check`.
- **Notes for the next agent:**
  - Numbering is settled in D1: ADR-0091, SPEC-0008-R36, SPEC-0008 v0.23. PR bgeneto/seeky#211 (short-document plan) adds ADR-0090, R35 and v0.22 to the same index and changelog rows; the PR that merges second resolves them.
  - Schema v14 and SPEC-0006-R59 / SPEC-0007-R62 were free on `main` at `e552dfec`. Check again before S1.2.
  - 0.7.3 shipped schema v11 (`git show v0.7.3:crates/seeky-store/src/schema.rs`); v12 (ADR-0077) and v13 (ADR-0087) are Unreleased. A real upgrade therefore runs v11 → v12 → v13 → v14 in one open, together with the ADR-0081 and ADR-0087 backfills. The end-to-end test starts from v11 for that reason.
  - This plan does not touch ADR-0087's `encoding_backfill_v1` or its `lossy_replacements` guard bypass. Both mechanisms can bypass the replay guard; keep them independent.
  - The fast-lane commit deletes and re-inserts the file row (`crates/seeky-store/src/writer.rs` `commit_file`), so the stamp must be written in the `INSERT` and in the OCR-preserving `UPDATE` path, or the next bump re-extracts the file again.

## Context and goal

**Trigger case.** Commit `e552dfec` (`fix(extract): keep the space between formatted runs in DOCX/PPTX/ODT`) changed the extracted text of `.docx`, `.pptx`, and `.odt` files. Word, PowerPoint, and LibreOffice often keep the space between two differently formatted words in a run of its own. 0.7.3 dropped that run, so `Quarterly Revenue` was indexed as `QuarterlyRevenue`, and a search for `revenue` missed the file. Installs that indexed these files with 0.7.3 keep the glued text until each file changes on disk. The fix's CHANGELOG entry says so.

**Why nothing re-extracts them today** (paths at `e552dfec`):

- `TEXT_INPUT_RECIPE_VERSION` (`crates/seeky-store/src/schema.rs:43`) versions only the embedding input recipe. It feeds the space key, so bumping it starts a new generation that re-embeds every passage. Generation builds reuse the stored passages, so a bump re-extracts nothing either.
- The startup reconcile skips every file whose stored signature matches (`crates/seeky-engine/src/indexing/reconcile.rs:585`). SPEC-0007-R27 requires this: "not extract or embed a file whose signature is unchanged".
- The fast lane's replay guard turns a job for an unchanged signature into a no-op (`crates/seeky-engine/src/indexing/lanes.rs:375-392`, SPEC-0007-R10). The guard is bypassed only by partial coverage (ADR-0058) and by ADR-0087's `lossy_replacements > 0` flag. The second is a one-off: `crates/seeky-store/src/db.rs` `mark_files_need_encoding_repair` sets the flag to force re-extraction, and `encoding_backfill_v1` runs once.
- Nothing records which extractor version produced a file's stored text. A build cannot tell an old `.docx` row from a current one.

The repository already holds three one-off backfills of this kind: ADR-0081 `doc_context`, ADR-0087 `encoding_backfill_v1`, and the draft short-document backfill. Each new extractor fix would need a fourth: new store code, a `store_meta` key, a writer command, and an ADR.

**Preliminary audit** of extractor commits since `v0.7.3` (`git log v0.7.3..main -- crates/seeky-extract/src`, preview excluded). S1.1 confirms it:

| Commit | Changes stored output of | Needs a bump? |
|---|---|---|
| `e552dfec` space between formatted runs | `docx`, `pptx`, `odt` | **Yes**: the trigger case |
| `aaabf3cd` ODF without `mimetype`, `7f188cfe` encrypted ODF | `odt` skip outcome (and new `ods`/`odp`) | Covered by the `odt` bump; `ods`/`odp` see Q2 |
| `d9e73d8c`, `0f8fe63f` ODS/ODP spaces and nested paragraphs | `ods`, `odp` | No: these formats are new in Unreleased, so released installs have no rows (Q2) |
| `5d94b241`, `128fa85d` layered encoding detection | text family | No: ADR-0087's backfill already targets the affected files |
| `85ee5fb8` MHTML unwrapping | `.mhtml`/`.mhtm`, new extensions | No: the files are new to the index, and reconcile finds them |
| `02756f48`…`a12adb2c` image OCR | `image`, new in Unreleased | No |
| `1190572b` linear entity decoding | none (same output, faster) | No |
| `b5bac839` code distillation | the embedding input, not the stored text | No: input-recipe territory, out of scope |

**Goal.** Every indexed file records the extraction recipe that produced its stored text. When a build changes a format's recipe, Seeky re-extracts the files of that format once, in the background, without blocking search, without re-extracting or re-embedding files of other formats, and without a bespoke backfill per fix. **Done when** a 0.7.3-era database opened by the new build re-extracts its `.docx`/`.pptx`/`.odt` files exactly once and finds `revenue` in the trigger fixture. Its other files are not extracted, and a second open does no recipe work.

## Scope and non-scope

- **In scope:**
  - A per-format **extraction recipe version** (`u32`), declared in one exhaustive table in `seeky-extract` and exposed through the `ExtractionService` seam (`seeky-core`).
  - A per-file stamp (`files.extract_format`, `files.extract_version`) written by every fast-lane commit, including skip rows. A per-root sweep stamp (`roots.extract_recipes`) records the table a root was last swept against.
  - Schema v13 → v14 forward migration, with upgrade tests from v13 (the previous schema) and from v11 (the schema 0.7.3 shipped) through v12 and v13.
  - A stale-recipe rule in the fast-lane replay guard, and a resume rule for partial files (ADR-0058).
  - A per-root **upgrade sweep** after each successful root reconcile. It enqueues fast-lane jobs for that root's stale rows with a new persisted trigger `ExtractorUpgrade`, which runs behind all pending text work.
  - A recipe-pin test that fails when a format's fixture output changes without a version bump, and a one-line AGENTS.md §6 rule.
  - The first bump: `docx`, `pptx`, `odt` → 2.
  - ADR, SPEC-0006/0007/0008 amendments, and microbenchmarks of the sweep query and the steady-state check.
- **Not in scope:**
  - Chunking changes: they have the chunking key and generations (ADR-0069). Embedding-input changes, such as code distillation: `TEXT_INPUT_RECIPE_VERSION` and generations. OCR text: SPEC-0009's per-page provenance already versions it.
  - Engine-side `prepare_file` changes, such as `doc_context` or the short-document floor. They keep their own targeted backfills (Q3).
  - Reworking ADR-0087's `encoding_backfill_v1` or ADR-0081's backfill onto this mechanism.
  - Any UI. Re-extraction shows as ordinary pending indexing work (ADR-0012 minimal UI, Q4). No new setting.
  - Changing SPEC-0008-R10/R13. An existing version is still never replaced by a skip (Q1).
  - Bumping `pdf`. The mechanism allows it, but a PDF bump has an OCR cost (see Risks) that a future plan must weigh.

## Approach and rejected alternatives

### Recipe table (seeky-extract, seeky-core)

- `crates/seeky-extract/src/recipe.rs` holds `pub const fn recipe_version(format: DocumentFormat) -> u32`, an exhaustive `match` with no wildcard arm. Adding a `DocumentFormat` variant fails to compile until it has a version.
- **Version 1 of every format means "the output of 0.7.3 and earlier builds".** A NULL stamp in the store means version 1. The initial table sets `docx`, `pptx`, `odt` to 2 and every other format to 1.
- **The rule:** a change that alters any part of `ExtractedDocument` for unchanged input bumps every affected format. That covers text, blocks and their spans, locators, language, partial/coverage, and the skip outcome. A change in a shared helper (`normalize.rs`, `read.rs`, `xml.rs`, `office.rs` run handling) bumps each format that reaches it. A dependency upgrade that changes output (PDFium, `calamine`, `zip`) counts as an extractor change.
- `seeky-core` gains `ExtractRecipe { format: DocumentFormat, version: u32 }`, `DocumentFormat::parse(label)` (the inverse of the existing `label()`), and a required method `ExtractionService::recipe_version(&self, format) -> Option<u32>`. The result is `None` when the service cannot extract that format in this build, such as `pdf` without PDFium. `GuardedExtraction` delegates. Test fakes return `Some(1)`.

### Store (schema v14)

- `files.extract_format TEXT`: the `DocumentFormat::label()` of the format that produced the stored text, from `ExtractedDocument::format`. That is the content-detected format, not the extension.
- `files.extract_version INTEGER`. Both are NULL for rows written before v14, which means legacy, version 1.
- `roots.extract_recipes TEXT`: the canonical JSON `{label: version}` table this root was last swept against. NULL means never swept. It is a column, not a `store_meta` key, so it goes away with the root.
- Index `idx_files_extract_recipe ON files(root_id, extract_format, extract_version)`.
- The migration follows `migrate_v12_to_v13`: one `IMMEDIATE` transaction, `PRAGMA table_info` checks so it is idempotent, `CREATE INDEX IF NOT EXISTS`, and `user_version = 14`. A failed step leaves the store at v13 (SPEC-0006-R3).
- The store never interprets versions. `stale_extractions(root_id, selectors, limit)` takes `(label, extensions, current_version)` selectors from the engine and returns `(root_id, rel_path)` rows matching `extract_format = label AND extract_version < current`, or, for legacy rows, `extract_format IS NULL AND ext IN (extensions) AND current > 1`. It compares with `<`, never `!=`: a row stamped by a newer build is not stale for an older one.

### Engine

1. **Stamp.** `file_record_of` stamps `(prepared.format, service.recipe_version(format))` on every fast-lane commit. `commit_empty_skip_row` stamps `format_of(path)`. A later bump therefore also retries a format's skip rows, such as `.odt` files 0.7.3 called corrupt (`aaabf3cd`). `CommitFileSegment` keeps the stamp of the range it extends.
2. **Replay guard** (`lanes.rs` `fast`). A file whose stamp is older than the current version for its format is treated as changed, like partial coverage. Its format is the stamped one, or `format_of(path)` for a legacy row. A partial file (ADR-0058) whose stamp is not current restarts at offset 0 instead of resuming, so one file's passages never mix two recipes. SPEC-0008-R10/R13 hold: if the new pass ends in a skip or covers less, the stored version stays with its old stamp.
3. **Upgrade sweep.** It runs after each root reconcile that found the root available: at open (`start_reconcile(All)`), on root resume, and on a new root. If `roots.extract_recipes` equals the build's canonical table, it does nothing more than read that one row. Otherwise it queries the root's stale rows, enqueues fast-lane jobs (`JobTrigger::ExtractorUpgrade`) in batches of 500 through the existing `EnqueueJobs` (jobs coalesce on `(root, path, lane, generation)`), wakes the lanes, and then writes the root's stamp. An unavailable root (an unplugged drive or an offline share) is skipped with its stamp unchanged, so it is swept when it comes back. It logs counts and format labels only (SPEC-0017).
4. **Trigger.** `ExtractorUpgrade` is a persisted string, band 5 (like `OcrBackfill`, SPEC-0007-R46) with an aging floor of band 4. It never outranks pending watcher, reconcile, or user work, and it never blocks search: the lanes yield to queries (SPEC-0007-R6/R18) as for any job.
5. **Embeddings.** A re-extracted file gets the normal semantic job. A passage whose embedding input did not change takes its vector from the embedding cache (`UNIQUE(space_key, embed_key)`) with no inference. Files of other formats get no job at all.

### Why it is safe under interruption

The per-file stamp is the truth, and the per-root stamp is only a "nothing left to enqueue" shortcut. Jobs are durable rows. A crash before the root stamp is written re-runs the sweep, which re-enqueues the same rows idempotently. A crash after it leaves the jobs pending, and they replay. A file whose new pass fails keeps its old stamp. It is retried at the next bump or when it changes, not at every open.

### Rejected alternatives

| Alternative | Why it lost |
|---|---|
| A one-off backfill per fix (`docx_space_backfill_v1`, the ADR-0081/0087 pattern) | Needs new store code, a meta key, a writer command, and an ADR for every fix. It records nothing about what produced a row, and three already exist. |
| One global extractor version | A DOCX fix would re-extract every PDF and text file. That fails the goal and P4. |
| A version per extractor struct | Extractor identities are not persisted or stable. `TextExtractor` serves a dozen formats, and shared helpers (`office.rs`) cut across extractors. `DocumentFormat::label()` is already a persisted, stable key. |
| Bump `TEXT_INPUT_RECIPE_VERSION` or the chunking key | Wrong layer: it rebuilds the generation, re-embeds everything, and still re-extracts nothing. |
| Compare recipes inside the reconcile walk | Staleness is a database property. A query is cheaper than a walk and stays off the I4 reconcile path. The walk would also re-check every file at every open. |
| Re-extract everything and commit only changed hashes | A full extraction pass of the library at every upgrade: CPU hours on large libraries. |
| A global `store_meta` fingerprint instead of per-root stamps | A root that is offline at upgrade time would never be swept. |
| Re-extract lazily when a file shows up in results | The bug hides the file from the results that would trigger it. |
| Tell users to run "Reindex all" | Costly, and it puts an engine defect on the user. |

### Binding documents changed

- **New ADR** (ADR-0091) states the recipe rule, the NULL ≡ 1 convention, the stamp, the sweep, the trigger and band, the replay-guard and resume rules, what a recipe does not cover, and the initial table. It supersedes nothing.
- **SPEC-0006**: new R59 (v14 columns, migration, stale query), schema step 14, §4.2 DDL, v0.18.
- **SPEC-0007**: new R62 (stamp, stale-recipe guard, per-root sweep, `ExtractorUpgrade` band 5 with aging floor 4). R27 and R10 gain the exception "…whose signature is unchanged **and whose extraction recipe is current**". The trigger table gains the row. v0.22.
- **SPEC-0008**: new R36 (recipe table, bump rule, pin test). Version: the next one after the short-document amendment.

## Waves

### Wave 1 — Records

**Gate:** docs only. `python tools/spec-tests/spec_tests.py --check` and `python tools/plan-status/plan_status.py --check`.

- [x] S1.1 Write the ADR (ADR-0091) from `docs/adr/_template.md`, status Proposed. Confirm the preliminary audit table, put the initial version table in the ADR, and update `docs/adr/README.md`. It is accepted by the maintainer or a delegated reviewer (ADR-0029) before any Wave 2 code merges.
- [x] S1.2 Amend SPEC-0006 (R59 `Open`, step 14, DDL, changelog, v0.18), SPEC-0007 (R62 `Open`, R10 and R27 wording, trigger table, changelog, v0.22), and SPEC-0008 (R36 `Open`, changelog, next version). Update `docs/specs/README.md`. Add one line to AGENTS.md §6 (Rust or Models): "An extractor change that alters output for unchanged input bumps the format's recipe version (ADR-0091)."

**Acceptance:** the ADR is Accepted; the new requirements are listed with named tests and status `Open`; both checks pass.
**Tests:** none (docs).

### Wave 2 — Recipe table and pin (seeky-core, seeky-extract)

**Gate:** `cargo test -p seeky-core -p seeky-extract -p seeky-engine`, clippy `-D warnings` with and without `hw-tests`, and the full §5 green suite. No runtime behavior changes yet.

- [x] S2.1 Add `ExtractRecipe`, `DocumentFormat::parse`, and `ExtractionService::recipe_version`. Add `crates/seeky-extract/src/recipe.rs` with the initial table and wire `InProcessExtraction` (`None` for a format with no extractor) and `GuardedExtraction` (delegates). Update every test fake: `seeky-engine` `indexer.rs`, `lanes.rs`, `extraction.rs`, `examples/extraction_panic_gate.rs`, and `seeky-extract/tests/extraction_conformance.rs`.
- [x] S2.2 Add the recipe pin, `crates/seeky-extract/tests/recipe_pins.rs`. For each non-PDF format, take one synthetic fixture (reuse the `format_goldens.rs` builders, moved to `tests/common/` if needed), hash a canonical serialization of the `ExtractedDocument` (text, block kinds and spans, locators, language, partial) with BLAKE3, and compare against a `(format, version, hash)` table. A hash change with an unchanged version fails, and the message names the format and says to bump it or justify the change in the table. The PDF pin runs under `hw-tests`.

**Acceptance:** every `DocumentFormat` has a version ≥ 1; only `docx`, `pptx`, `odt` are 2; a deliberate output change on a fixture without a bump fails the pin test; no indexing behavior changes.
**Tests (written first, SPEC-0008-R36):**
- unit `every_document_format_has_a_recipe_version` (`recipe.rs`)
- unit `initial_recipe_table_bumps_only_docx_pptx_odt` (`recipe.rs`)
- unit `document_format_label_round_trips_through_parse` (`seeky-core`)
- unit `recipe_version_is_none_for_a_format_the_service_cannot_extract` (`registry.rs`, PDF without PDFium)
- unit `guarded_extraction_delegates_recipe_versions` (`seeky-engine` `extraction.rs`)
- integration `extract_recipe_pins_match_fixture_output` and `recipe_pin_rejects_an_output_change_without_a_bump` (`recipe_pins.rs`; the second drives the comparison with a fake hash)

### Wave 3 — Schema v14 and stamps (seeky-store)

**Gate:** `cargo test -p seeky-store` plus the full green suite. Store-only behavior.

- [x] S3.1 Add the v13 → v14 migration: `files.extract_format`, `files.extract_version`, `roots.extract_recipes`, `idx_files_extract_recipe`, and `LATEST_SCHEMA = 14`. The fresh-store DDL includes them, and the open path runs v11 → v12 → v13 → v14.
- [x] S3.2 Add `FileRecord.extract_recipe: Option<ExtractRecipe>`. `commit_file` writes it in the `INSERT` and in the OCR-preserving `UPDATE`. `CommitFileSegment` keeps the stored stamp. Add the reader `file_extract_recipe(file_id)`. Rename and move keep the stamp.
- [x] S3.3 Add `stale_extractions(root_id, selectors, limit)`, the reader `root_extract_recipes(root_id)`, and `WriteCommand::RecordRootExtractRecipes { root_id, recipes }`.

**Acceptance:** a v13 store and a v11 store (the schema 0.7.3 shipped) open and migrate in place with every legacy row NULL; a second open runs no DDL; a commit round-trips its stamp; the stale query returns exactly the bumped formats' old and legacy rows of the asked root, never a newer-stamped row.
**Tests (written first, SPEC-0006-R59; upgrade tests per AGENTS.md §6):**
- unit `schema_v13_migrates_to_v14_and_is_idempotent` (builds a realistic v13 store: columns dropped, `user_version = 13`)
- unit `schema_v11_store_migrates_through_v12_and_v13_to_v14` (the 0.7.3 schema: `doc_context` and `lossy_replacements` dropped, `user_version = 11`)
- unit `failed_v14_step_leaves_the_v13_store_unchanged` (SPEC-0006-R3)
- unit `fresh_store_is_created_at_v14_with_extract_recipe_columns`
- unit `file_commit_persists_extract_recipe`, `ocr_preserving_update_restamps_extract_recipe`, `renamed_file_keeps_its_extract_recipe`
- unit `stale_extractions_match_old_and_legacy_rows_of_bumped_formats_only`, `stale_extractions_ignore_newer_versions`, `stale_extractions_are_scoped_to_one_root`
- unit `root_extract_recipes_round_trip_and_go_with_the_root`

### Wave 4 — Re-extraction (seeky-engine)

**Gate:** `cargo test -p seeky-engine` plus the full green suite. Budgets it can affect: R5 (cold start; the sweep is off the open path), I1 (band ordering keeps watcher changes first), I4 (the reconcile walk is unchanged), S5 (interference: the same lanes yield to queries).

- [x] S4.1 Stamp in `file_record_of` and `commit_empty_skip_row`. Add the stale-recipe exception to the replay guard and the restart-at-0 rule for stale partial files.
- [x] S4.2 Add `JobTrigger::ExtractorUpgrade` to `ALL`, `as_str`/`parse`, band 5, aging floor 4, and to the store's aged ready-window query (SPEC-0007-R48).
- [x] S4.3 Add `Scheduler::sweep_stale_extractions(root)`, run after each successful root reconcile. It skips unavailable roots, enqueues in batches, wakes the lanes, writes the root stamp, and logs counts.
- [x] S4.4 Add the end-to-end upgrade test file `crates/seeky-engine/tests/extractor_upgrade.rs`.

**Acceptance:** with a counting extractor, a bump re-extracts only the bumped formats' files, once; unchanged recipes cause zero extractions and zero jobs; a query during the sweep returns without waiting; an offline root is swept when it returns; the trigger fixture finds `revenue` after the upgrade.
**Tests (written first, SPEC-0007-R62):**
- unit `stale_recipe_bypasses_the_unchanged_signature_guard`, `current_recipe_keeps_the_replay_guard`, `stale_recipe_partial_file_restarts_from_the_beginning`, `skip_row_is_stamped_with_its_format_recipe`, `failed_reextraction_keeps_the_stored_version_and_stamp` (`lanes.rs`)
- unit `extractor_upgrade_trigger_round_trips_and_ranks_behind_text_work` (`seeky-core` `indexing.rs`)
- integration `recipe_bump_reenqueues_only_the_bumped_formats`, `unchanged_recipes_do_no_upgrade_work`, `upgrade_sweep_is_idempotent_after_an_interruption`, `offline_root_is_swept_when_it_becomes_available`, `search_is_served_while_the_upgrade_sweep_runs` (`extractor_upgrade.rs`)
- integration `upgraded_0_7_3_store_reextracts_glued_docx_words_once` (`extractor_upgrade.rs`). It builds a v11 store, the schema 0.7.3 shipped, with a `.docx` committed as 0.7.3 text (`QuarterlyRevenue`, unchanged signature) and a `.txt`. After opening, `revenue` finds the `.docx`, the `.txt` is not extracted and keeps its vector entries, and a second open does no recipe work.

### Wave 5 — Measure and close

**Gate:** the full §5 green suite; numbers recorded in the Log.

- [x] S5.1 Add the microbenchmarks `stale_extraction_query_microbenchmark_at_100k_files` (seeky-store; a synthetic store with 100k files, 20k of them stale, mixed legacy and stamped) and `unchanged_recipe_check_microbenchmark` (one root row read). Record p50/p95 in the Log and confirm that `Engine::open` does no added work (R5).
- [x] S5.2 Mark R59, R62, and R36 `Implemented` and check that `spec_tests.py --check` passes. Propose in the PR description (shared files, AGENTS.md §4.6) a CHANGELOG entry and a rewrite of the `e552dfec` entry's last sentence: files indexed by 0.7.3 are now re-extracted once after the upgrade. Set the plan `done`.

**Acceptance:** the sweep query on 100k files takes well under a second and runs off the open path; the steady-state check is one indexed row read per root; every check is green.
**Tests:** the two microbenchmarks; the full suite.

## Affected files and modules

- `crates/seeky-core/src/extraction.rs` (`ExtractRecipe`, `DocumentFormat::parse`, `ExtractionService::recipe_version`), `crates/seeky-core/src/indexing.rs` (`JobTrigger::ExtractorUpgrade`).
- `crates/seeky-extract/src/recipe.rs` (new), `registry.rs`, `lib.rs`; `crates/seeky-extract/tests/recipe_pins.rs` (new), `tests/extraction_conformance.rs`, and possibly `tests/common/`.
- `crates/seeky-store/src/schema.rs`, `db.rs`, `writer.rs`, `reader.rs`, `jobs.rs`, `lib.rs`.
- `crates/seeky-engine/src/indexing/lanes.rs`, `scheduler.rs`, `reconcile.rs` (the post-reconcile hook only), `crates/seeky-engine/src/indexer.rs`, `extraction.rs`, `examples/extraction_panic_gate.rs`; `crates/seeky-engine/tests/extractor_upgrade.rs` (new); `tools/seeky-bench` only if it builds `FileRecord` literals.
- `docs/adr/` (new ADR and index), `docs/specs/SPEC-0006…`, `SPEC-0007…`, `SPEC-0008…`, `docs/specs/README.md`, `AGENTS.md` §6 (one line).

**Public contracts changed (AGENTS.md §4.2) and compatibility:**

- **SQLite schema v13 → v14.** Additive nullable columns and one index, migrated in place. Existing databases keep every row: v11 from 0.7.3 runs each step in turn (v12, v13, v14), and v12/v13 from dev builds run the remaining steps. Legacy rows read as version 1, so after the upgrade only `.docx`/`.pptx`/`.odt` rows (and their skip rows) are re-extracted, once per root. A v14 database opened by an older build is refused as too new (the existing SPEC-0006 rule for every schema step).
- **Persisted enum.** The job trigger `"ExtractorUpgrade"`. Older builds never see it, because they refuse v14.
- **`seeky-core` trait.** `ExtractionService` gains a required method. Every in-repo implementor is updated in S2.1, and there are no out-of-repo implementors.
- **`seeky-store` API.** A `FileRecord` field, a query, a reader, a write command.
- **Unchanged:** Tauri commands, events and payloads (`IndexStatus`, `LaneStatus`, `RootCoverage`), the TypeScript API, the `Engine` API, settings keys and the settings file (an old settings file loads unchanged), model and provisioning manifests, and the shapes of log records that diagnostics read. The new log line uses an existing target and carries counts and format labels only.
- **Unreleased dev databases** that indexed `.docx` after `e552dfec` have NULL stamps and are re-extracted once. That costs time and changes nothing else.

## Risks and rollback

| Risk | How it shows | Mitigation / rollback |
|---|---|---|
| A bump on a large library (for example 20k `.docx`) keeps a core busy for a while | Long background indexing after an upgrade | Band 5 behind all text work; lanes yield to queries; the governor pauses on battery and under memory pressure; unchanged passages reuse cached vectors. S5.1 measures it. |
| A forgotten bump | A fixed extractor leaves old rows stale, as today | The pin test catches output changes the fixtures can see; the AGENTS.md rule and the ADR cover review. |
| A new recipe regresses and fails many files | Re-extraction jobs end skipped or failed | SPEC-0008-R10/R13: the stored version is never replaced by a skip, so no content is lost; a patch release lowers the version, and the files are not retried at every open. |
| A future PDF bump drops OCR passages of mixed PDFs | Re-OCR work after a PDF bump | `commit_file` re-inserts the row; only the image-only path preserves OCR. The ADR requires a PDF bump to weigh OCR cost first; out of scope here. |
| A partial file resumed under a new recipe | Passages from two recipes in one file | The restart-at-0 rule and its named test. |
| An offline root at upgrade time | Its rows stay stale | The per-root stamp is written only after a successful sweep; the root is swept on resume. |
| Interaction with ADR-0087 | Double re-extraction of one text file | Both flags bypass one guard; one job coalesces on its key; harmless. |

**Rollback by wave.** Waves 1–2: revert, no persisted effect. Wave 3: the v14 columns must stay once a build with them has shipped, because lowering `LATEST_SCHEMA` makes every v14 database too new. Roll back by reverting Wave 4 only; the stamps then sit unused. Wave 4: revert, and the guard and reconcile return to signature-only. Field kill switch: a patch release sets the bumped formats back to 1; the sweep then finds nothing, and already-queued jobs finish harmlessly.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Should an `ExtractorUpgrade` re-extraction that ends in a permanent skip (Encrypted, Corrupt) replace the stored version? Example: a password-protected `.odt` that 0.7.3 indexed as garbage (`7f188cfe`). | Keep SPEC-0008-R10/R13 (old version stays); replace for `ExtractorUpgrade` jobs only | Keep R10/R13. A recipe regression then cannot wipe indexed content. Revisit with field evidence. | none (default chosen) |
| Q2 | Bump `ods`/`odp` to 2 so dev databases indexed before `d9e73d8c`/`0f8fe63f` are refreshed? | 1; 2 | 1. Released installs have no `ods`/`odp` rows, as the brief says; a dev database can be reindexed by hand. | S2.1 |
| Q3 | Should the short-document plan's `short_document_backfill_v1` use this mechanism? | Keep its targeted backfill; express it as a bump | Keep its backfill. Its change is in engine-side `prepare_file`, and it targets only `Empty`-skipped files, which is cheaper than a format bump. Coordinate numbering only. | none |
| Q4 | Show "updating N files after an upgrade" in the UI? | No; a status line | No (ADR-0012). The jobs count as ordinary pending work. | none |

## Decisions

### D1 — Approval answers and numbering (2026-12-09)

- By: maintainer (approval in chat, taking the plan's recommendations)
- Q1: keep SPEC-0008-R10/R13; a re-extraction that ends in a skip never replaces the stored version.
- Q2: `ods`/`odp` stay at version 1.
- Q3: the short-document plan keeps its targeted `short_document_backfill_v1`.
- Q4: no UI; the jobs show as ordinary pending work.
- Numbering: the short-document plan took ADR-0090, SPEC-0008-R35 and SPEC-0008 v0.22 (PR bgeneto/seeky#211). This plan takes ADR-0091, SPEC-0008-R36 and v0.23. Whichever PR merges second resolves the SPEC-0008 changelog and index rows.
- The `pptx` bump to 2 also covers `ba7eb5fb` (slide-number and date placeholders no longer indexed, on `main` since 2026-12-09); the `odp` preview change `645d30b3` is preview-only and needs no bump.

### D2 — PDF and xls have no recipe pin yet (2026-12-09)

- By: claude-opus-5.5 (implementer)
- The plan put the PDF pin under `hw-tests`. A pin that needs the provisioned PDFium library cannot run in CI and would only check a hash recorded on one machine, so PDF is listed in `UNPINNED` with its reason, like `xls` (a binary BIFF workbook no test here synthesizes). Both formats keep version 1 and the AGENTS.md rule still binds them; a later plan can add a PDF fixture pin when PDF output is next changed.
- The pin was proven: disabling the PPTX placeholder skip (`ba7eb5fb`) fails `extract_recipe_pins_match_fixture_output` with the bump message.

### D3 — `ExtractorUpgrade` coalesces like `OcrBackfill` (2026-12-09)

- By: claude-opus-5.5 (implementer)
- SPEC-0007-R62 sets the band and aging floor but not the coalescing rule. A sweep enqueued onto a row that is already pending would otherwise reset its attempts and clear its backoff, so a recipe bump could retry a failing file early. `ExtractorUpgrade` therefore joins `OcrBackfill` as the weakest trigger (SPEC-0007-R46): onto a pending row it changes nothing; a finished row is re-armed as usual. The pending row still runs, and the replay guard then re-extracts the file because its stamp is stale.

### D4 — The sweep lives in the reconcile coordinator; a test-only extraction opener (2026-12-09)

- By: claude-opus-5.5 (implementer)
- S4.3 named `Scheduler::sweep_stale_extractions`. The sweep must run after each root's successful reconcile and inside the same run, so the run's report and its `wait_for_reconcile` cover it; it therefore lives in `ReconcileCoordinator::sweep_stale_extractions`, fed by `set_recipe_source` from the engine's extraction service. Behaviour is as specified.
- The integration tests need a counting extractor with chosen recipe versions, which no engine opener accepted. `Engine::open_lexical_with_extraction_for_test` is added beside the existing `#[doc(hidden)]` `*_for_test` openers; it is test-only and changes no production path.
- `upgraded_0_7_3_store_reextracts_glued_docx_words_once` seeds a current store with NULL stamps and no root table, which is exactly what the v11 → v14 migration leaves (S3.1's `schema_v11_store_migrates_through_v12_and_v13_to_v14` proves that step). The lexical engine has no vectors, so "keeps its vector entries" is shown by the `.txt` not being extracted and keeping its seeded passage.

## Log

- 2026-12-08 — claude-opus-5-5 (side session of the `e552dfec` fix) — plan drafted after `e552dfec` left 0.7.3-indexed `.docx`/`.pptx`/`.odt` text stale; status draft, awaiting approval.
- 2026-12-09 — claude-opus-5.5 — approved by the maintainer in chat with the recommended Q1–Q4 answers (D1); branch merged with `main`; ADR number 0091; owner taken.
- 2026-12-09 — claude-opus-5.5 — S1.1 done: audit confirmed against `git log v0.7.3..main` (new since the draft: `ba7eb5fb` covered by the pptx bump; `a0da9d3d`/`d7abe816` deadline-only, no bump; `24774ef0` removed extension, reconcile handles it; `8ca974e1` engine-side doc_context). ADR-0091 written, Accepted on the maintainer's approval, indexed.
- 2026-12-09 — claude-opus-5.5 — S1.2 done: SPEC-0006 v0.18 (R59 Open, schema step 14), SPEC-0007 v0.22 (R62 Open, R10/R27 recipe exception, band table and `JobTrigger` sketch gain `ExtractorUpgrade`), SPEC-0008 v0.23 (R36 Open), spec index, and the AGENTS.md §6 line.
- 2026-12-09 — claude-opus-5.5 — S2.1 done: `DocumentFormat::ALL`/`parse`, `ExtractRecipe`, required `ExtractionService::recipe_version`; `seeky-extract` `recipe.rs` (docx/pptx/odt = 2, rest 1); `InProcessExtraction` answers only for formats it has an extractor for (PDF needs PDFium); `GuardedExtraction` delegates; every in-repo fake returns `Some(1)`. No runtime behavior change.
- 2026-12-09 — claude-opus-5.5 — S2.2 done: `recipe_pins.rs` pins 23 formats (BLAKE3 of the canonical output, timings excluded); PDF and xls unpinned with reasons (D2). Wave 2 accepted: every format has a version ≥ 1, only docx/pptx/odt are 2, an output change without a bump fails.
- 2026-12-09 — claude-opus-5.5 — S3.1 done: `migrate_v13_to_v14` (guarded ALTERs, `CREATE INDEX IF NOT EXISTS`, one IMMEDIATE transaction), fresh DDL at v14, open path chains v11 → v12 → v13 → v14. Tests: v13 and v11 upgrades with legacy NULL stamps and an idempotent second open, rollback to v13 on a failed step, fresh store at v14.
- 2026-12-09 — claude-opus-5.5 — S3.2–S3.3 done in one commit (shared files): `FileRecord.extract_recipe` written by the INSERT and the OCR-preserving UPDATE, kept by renames, read by `file_extract_recipe`; `StaleSelector` + `stale_extractions` (`<` only, legacy NULL rows by extension when current > 1, one root, limit), `root_extract_recipes` and `RecordRootExtractRecipes`. Note for S4.1: `CommitFileSegment` re-commits the row from the segment's `FileRecord`, so the lane must stamp segments too or the stamp resets to NULL. Every `FileRecord` literal gains `extract_recipe: None` until S4.1.
- 2026-12-09 — claude-opus-5.5 — S4.1 done: `PreparedFile.extract_recipe` set by `prepare_file` from the content-detected format (segments carry it through `file_record_of`), skip rows stamped from the extension's format; the replay guard re-extracts an unchanged file whose stamp (legacy NULL = 1) is below the build's recipe, and a stale partial file restarts at 0. The five lane tests pass; two fail with stale detection disabled. Fixture text is long because this branch predates the ADR-0090 floor.
- 2026-12-09 — claude-opus-5.5 — S4.2 done: `JobTrigger::ExtractorUpgrade` (persisted `ExtractorUpgrade`, band 5, aging floor 4; the aged ready-window query is generated from `ALL`). Like `OcrBackfill` it is the weakest trigger when rows coalesce: onto a pending row it changes nothing, so a sweep never escalates or clears another job's backoff (D3); a finished row is re-armed. Store test `extractor_upgrade_leaves_pending_rows_and_rearms_done_rows` fails without the rule.
- 2026-12-09 — claude-opus-5.5 — S4.3–S4.4 done in one commit (the sweep's tests are the S4.4 file): `ReconcileCoordinator::sweep_stale_extractions` runs after each available root's successful reconcile, compares the stored table with the build's canonical JSON table, enqueues stale rows with `ExtractorUpgrade` in batches, then stores the table (D4). Six integration tests in `extractor_upgrade.rs` pass; all six fail with the sweep disabled.
- 2026-12-09 — claude-opus-5.5 — S5.1–S5.2 done; plan done. Microbenchmarks (release, this machine): `stale_extractions` over 100,000 files with 20,000 stale (mixed stamped and legacy, all 25 format selectors) p50 14.83 ms, p95 15.28 ms; the unchanged-recipe check (one root row read) p50 0.0012 ms, p95 0.0014 ms. The sweep runs on the reconcile thread after each root's walk, never in `Engine::open` (R5 unchanged). SPEC-0006-R59, SPEC-0007-R62 and SPEC-0008-R36 are `Implemented`; `spec_tests.py --check` passes. CHANGELOG entry proposed in the PR description.
- 2026-12-09 — claude-opus-5.5 — Merged `main` (PR bgeneto/seeky#211, short-document passages) into the plan branch: ADR index, spec index (SPEC-0008 35/36), SPEC-0008 header/R35/R36/changelog (v0.23 over v0.22) resolved to keep both; `short_document_backfill.rs` gains `extract_recipe: None`; `extractor_upgrade.rs` now uses the shared `common::write_stored_zip`.
