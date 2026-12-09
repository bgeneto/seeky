# Short documents: index every text-bearing file, however short

- **Status:** done
- **Owner:** claude-opus-5.5 (session local_06ca8178)
- **Approved:** maintainer, in chat, 2026-12-09 (with the recommended answers to Q1 and Q2)
- **Updated:** 2026-12-09
- **Branch:** `plan/2026-12-08-short-document-passages`
- **Records:** a new ADR (next free number; partially supersedes ADR-0069 decision 1 for the short-document floor only); SPEC-0008 amendment (new R35, R8 wording, §4.5 `extract.chunk.*` row)

## Current state

- **Next:** none: plan done. The PR (bgeneto/seeky#211) waits for the maintainer's merge; its description carries the CHANGELOG line.
- **Work in progress:** none.
- **Verify before continuing:** `python tools/spec-tests/spec_tests.py --check`.
- **Notes for the next agent:**
  - The bug is not PPTX-specific. Every format behaves the same at the boundary (table below). Do not touch the PPTX or ODP extractors.
  - Keep `poc-v1` output byte-identical for every document the old code already chunked (D1). The property test in S2.1 is what proves it; without it the plan needs a chunking-key bump and a full re-index.
  - Engine-level fixture helpers (`write_stored_zip`, `write_test_pptx`) exist in `crates/seeky-engine/tests/preview_api.rs` once PR bgeneto/seeky#208 merges. Extract-crate tests have `Scratch::zip`.

## Context and goal

A presentation whose only slide holds a title and one short line is never findable by its words. The structured-preview plan met it in a test fixture (`preview_api.rs`, commit `c8e14f68` on PR bgeneto/seeky#208): the deck was "Strategy" plus a 27-character token, 36 characters in all. The fixture was lengthened to a sentence, which hid the cause.

**Root cause.** Two length floors in the deployed fast-lane path, both inherited from the PoC (`f77cfa02`):

1. `crates/seeky-engine/src/indexer.rs` `prepare_file`: extracted text under **20** trimmed characters → `PrepareError::TooShort`.
2. `crates/seeky-extract/src/chunk.rs` `chunk_text` (the deployed `poc-v1` 1,200/200 window): a window under **40** trimmed characters is not emitted. A document shorter than 40 characters therefore yields no chunk → `PrepareError::NoChunks`.

Both map to `JobErrorKind::Empty`: the file keeps its row and filename entry (SPEC-0008-R8) but has no passage, so content search never finds it. PR bgeneto/seeky#137 (`510c4f90`) fixed only the label (`Corrupt` → `Empty`) and wrote "it is still not indexed". Its test `short_well_formed_document_is_empty_not_corrupt` says "ADR-0069 keeps this behavior deployed". ADR-0069 actually keeps the 1,200/200 window and the `poc-v1` key. It never mentions a floor.

**Reproduction** (lexical-only engine, hardware-free, 2026-12-08). Each file was indexed through `Engine::index_path`, then searched by its token:

| File | Extracted text | Chars | Job | Found by its word |
|---|---|---:|---|---|
| pptx, title + token | `Strategy` / 27-char token | 36 | Skipped(Empty) | no |
| pptx, body only | 16-char token | 16 | Skipped(Empty) | no |
| pptx, title + three words | `Strategy` / `quarterly … roadmap` | 37 | Skipped(Empty) | no |
| docx, one line | 21-char token | 21 | Skipped(Empty) | no |
| odp, title + token | `Strategy` / 17-char token | 26 | Skipped(Empty) | no |
| pptx at the boundary | title + 30 chars | 39 | Skipped(Empty) | no |
| pptx at the boundary | title + 31 chars | 40 | Done, 1 passage | yes |

**Why it is a defect, not a design.** SPEC-0007-R15 (Accepted, Implemented) says a lexical-only engine "shall make every supported document findable by file name and by words". SPEC-0008-R8 reserves `Empty` for a document that "yields no extractable text". These floors break both for any document under 40 characters: title-only or one-line slides, short notes, one-line memos, small spreadsheets. By AGENTS.md §3 the specs win over the code. The fix still changes the output of the deployed chunking recipe that ADR-0069 keeps. That is a default (§4.1), so it goes through this plan and an ADR, not a direct fix.

**Done when:** every supported document whose extracted text contains at least one letter or digit has at least one passage and is found by its words. Whitespace- or punctuation-only text stays `Empty`. Existing installs pick up their previously skipped short files once, without a full re-index. The smoke gate holds.

## Scope and non-scope

- In scope:
  - the two floors (`prepare_file`, `chunk_text`);
  - a one-time startup backfill that re-enqueues `Empty`-skipped files;
  - the ADR and the SPEC-0008 amendment;
  - flipping `short_well_formed_document_is_empty_not_corrupt`;
  - the CHANGELOG entry.
- Not in scope:
  - the `structure-384-48` profile's `merge_tiny` (it already emits a single tiny chunk) and the chunking default switch (ADR-0069, S5.2 of `2026-12-05-sota-vector-and-storage-engine`);
  - image `Empty` skips (`ocr.image.min_bytes` / `min_side_px`, SPEC-0008-R33), which are a different rule;
  - ranking changes for short passages (if the gate shows a length-normalization problem, that is a new plan);
  - restoring the one-line fixture in `preview_api.rs` (optional, after both plans land).

## Approach and rejected alternatives

1. **Text floor.** In `prepare_file`, replace `chars().count() < 20` with "the trimmed text contains no alphanumeric character" (`char::is_alphanumeric`, Unicode-aware, so CJK and accented text count). The outcome stays `TooShort` → `Empty`.
2. **Chunk floor.** Keep `chunk_text`'s window loop and its 40-character fragment floor unchanged. After the loop, if no chunk was emitted and the trimmed text contains an alphanumeric character, emit the whole trimmed text as one chunk with its offsets. Whenever the old function returned at least one chunk, the output is unchanged by construction. Only documents that produced nothing before gain one passage. So `poc-v1` passages of every indexed document stay byte-identical (D1), and the key does not move.
3. **Backfill.** Add a one-time startup backfill, following the ADR-0087 `encoding_backfill_v1` pattern: a `store_meta` key `short_document_backfill_v1`. It re-enqueues fast-lane jobs for document-class files whose persisted skip reason is `Empty` (images excluded), at background priority, then marks done. Those files extracted to under 40 characters before, so re-extracting them is cheap, and a file that is still empty re-skips with the same label.
4. **Records.** A new ADR states the rule ("a text-bearing document yields at least one passage; `Empty` means no alphanumeric text") and partially supersedes ADR-0069 decision 1 for the floor only; the window, overlap, and key stay. SPEC-0008 gains R35 with the tests below. R8's "no extractable text" is clarified to "no alphanumeric text". The §4.5 `extract.chunk.*` row names the floor.

**Performance (P4).** Each previously skipped short file gains at most one passage of under 40 characters. There is no change to the window, the query path, or the store schema. The backfill re-extracts only files that were `Empty`. Expected impact on S*/I*/R* budgets is nil; the gate below measures it.

Rejected:

- **Declare the floor by design and document it.** It contradicts SPEC-0007-R15 and leaves title-only decks and short notes unsearchable, which is the gap a user sees.
- **Bump the chunking key / start a new generation.** That re-chunks and re-embeds every file to gain at most one passage per tiny file. The byte-identity property makes it unnecessary.
- **Drop the 40-character floor for every window.** That changes passages of long documents (tiny whitespace-heavy tails) and so needs the key bump above.
- **Put short text into the filename channel.** It mixes content into a separate channel contract and does not give the file a passage.
- **No floor at all (index punctuation-only text).** Lexical analyzers produce no terms from it. It adds empty-looking passages and dense noise for nothing.

## Waves

### Wave 1 — Records

- [x] S1.1 Write the ADR (rule, partial supersession of ADR-0069 decision 1, D1, backfill) and the SPEC-0008 amendment: R35 `Open`, R8 wording, §4.5 row, changelog, version 0.22. Update the ADR index and the spec index. Accepted by the maintainer or a delegated reviewer (ADR-0029) before S2.1 merges.

**Acceptance:** ADR Accepted; R35 present with its §6.1 test names; `python tools/spec-tests/spec_tests.py --check` passes (R35 is `Open`, so its tests may not exist yet).
**Tests:** docs only.

### Wave 2 — Floors

- [x] S2.1 `chunk_text` fallback (seeky-extract).
- [x] S2.2 `prepare_file` alphanumeric floor; rewrite the short-file test (seeky-engine).
- [x] S2.3 Engine integration: one-line Office/ODF documents are findable by their words.

**Acceptance:** each table row above ends `Done` with one passage and a search hit; whitespace- and punctuation-only files stay `Skipped(Empty)` with their filename entry; every existing chunking test and golden passes unchanged.
**Tests (written first, `// SPEC-0008-R35`):**
- unit `chunk_text_keeps_a_short_text_document_as_one_chunk` (`chunk.rs`);
- unit `chunk_text_emits_nothing_for_punctuation_only_text` (`chunk.rs`);
- property `chunk_text_is_unchanged_when_the_old_floor_kept_a_chunk`: a copy of the pre-change function as the oracle, over random text, including whitespace-heavy and >1,200-character inputs;
- unit `short_well_formed_document_is_indexed_and_textless_is_empty` (`indexer.rs`): 1, 20, and 39 alphanumeric characters → one chunk; whitespace-only and `"- • …"` → `TooShort`/`Empty`; malformed stays `Corrupt`. It replaces `short_well_formed_document_is_empty_not_corrupt`.
- integration `one_line_office_documents_are_findable_by_their_words` (`crates/seeky-engine/tests/extraction_wiring.rs`): a PPTX (title + short line), an ODP, a DOCX, an XLSX with one short cell, and a short `.txt`, each under 40 characters. Each job is `Done`, has one passage, and a search for its token returns it.
- the existing `every_document_format_indexes_and_is_findable` and `empty_and_image_only_documents_keep_a_filename_entry` pass unchanged.
**Gate:** the CI `Smoke gate` (sdc-smoke dev, lexical; ≤ 1.0 nDCG@10 drop, SPEC-0003). Because of D1, expect an unchanged configuration hash and score unless the corpus has documents under 40 characters. Record the result in the S2.3 Log line.

### Wave 3 — Existing installs

- [x] S3.1 Store: `short_document_backfill_v1` meta key, `needed`/`mark_done`, and a candidate query over `Empty`-skipped document-class files (seeky-store).
- [x] S3.2 Engine: run the backfill once at startup through the normal fast-lane enqueue (background priority, governor-respecting), then mark done (seeky-engine).

**Acceptance:** a store seeded with a pre-change `Empty` short PPTX and a pre-change `Empty` image finds the PPTX by its word after one restart; the image stays skipped; a second restart enqueues nothing.
**Tests:**
- unit `short_document_backfill_candidates_select_empty_documents_only` (seeky-store);
- integration `short_document_backfill_reindexes_previously_empty_files_once` (`crates/seeky-engine/tests/short_document_backfill.rs`): an upgrade test from the previous state, plus idempotence;
- unit `backfill_does_not_requeue_textless_files_forever`: a still-empty file re-skips and the meta key stays done.

### Wave 4 — Close

- [x] S4.1 Mark SPEC-0008-R35 Implemented, add the CHANGELOG `Unreleased` entry ("Short documents, such as a one-slide deck or a one-line note, are now found by their words"), and close the plan with the gate evidence.

**Acceptance:** §5 green; `spec_tests.py --check` and `plan_status.py --check` pass.
**Tests:** none new.

## Affected files and modules

- `crates/seeky-extract/src/chunk.rs`: `chunk_text` fallback and its tests.
- `crates/seeky-engine/src/indexer.rs`: `prepare_file` floor, `PrepareError` docs, the short-file test.
- `crates/seeky-engine/tests/extraction_wiring.rs`: new integration test.
- `crates/seeky-engine/tests/short_document_backfill.rs`: new.
- `crates/seeky-store/src/db.rs`, `reader.rs`: backfill meta key and candidates.
- `crates/seeky-engine/src/engine.rs`: startup backfill wiring.
- `docs/adr/` (new ADR, index); `docs/specs/SPEC-0008-document-extraction.md`, spec index; `CHANGELOG.md`.

**Public contracts (§4.2):**
- A new persisted `store_meta` key. No schema migration; old stores load and run the backfill once.
- The job outcome for 1–39-character documents changes from `Skipped(Empty)` to `Done`, so `IndexStatus`/health `Empty` counts drop for them.
- No Tauri command, event, setting, or log-record shape changes.

## Risks and rollback

- **Short passages rank too high for their terms** (BM25 length normalization). It shows as a smoke-gate drop or a `filename_partial` shift, the mechanism ADR-0069 recorded. Mitigation: the gate blocks the merge. Rollback: revert Wave 2; the backfill then re-skips the files as `Empty`.
- **PDF with a tiny text layer and OCR-candidate pages.** It is indexed with its short text, where before it was `Empty`. Check in S2.3 that the OCR candidate mark still schedules OCR for such a file (SPEC-0009-R12). If it does not, add the case to S2.3's test before merging.
- **Noise from tiny non-document files** (`.log`, data, `.toml` with one value) becoming searchable. They are supported documents and SPEC-0007-R15 already requires it. Watch the gate; no extra rule without evidence.
- **Backfill cost on a large install with many `Empty` files.** Each candidate extracted to under 40 characters before, so cost is bounded by file open + parse; it runs at background priority.
- **Rollback:** each wave reverts on its own. A reverted Wave 3 leaves the meta key unused. A reverted Wave 2 restores the floors, and newly indexed short passages are removed when the files next change or by a reconcile.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| Q1 | Does a change that leaves every existing `poc-v1` passage byte-identical need a chunking-key bump? | Keep `poc-v1` + backfill; bump the key and re-index | Keep `poc-v1` (D1), proven by the S2.1 property test | S2.1 |
| Q2 | Should the floor be "any alphanumeric" or a minimum token count? | ≥ 1 alphanumeric character; ≥ 1 token of ≥ 2 characters | ≥ 1 alphanumeric character: the simplest rule that satisfies SPEC-0007-R15; tighten only on evidence | S1.1 |

## Decisions

### D1 — Keep `poc-v1` byte-identical instead of moving the chunking key (2026-12-08)

- By: plan author (Claude Opus 5.5 session)
- Options: change the floor inside the window loop and bump the key; add a fallback that only fires when the old code emitted nothing
- Chosen: the fallback. Existing passages stay byte-identical, so no generation or re-embedding is needed (ADR-0069 decision 4: the generation is keyed by `poc-v1`). Pending reviewer confirmation as Q1.
- Revert: bump the key in a superseding ADR.

### D2 — Answers to the open questions (2026-12-09)

- By: maintainer (approval in chat, taking the plan's recommendations)
- Q1: keep `poc-v1`; D1 holds, proven by the S2.1 property test.
- Q2: the floor is "at least one alphanumeric character" (`char::is_alphanumeric`).
- ADR number: ADR-0090. The draft `2026-12-08-extractor-recipe-versions` named 0090 provisionally and takes the next free number when its S1.1 lands.

### D3 — S2.1–S2.3 in one commit; two test adjustments; OCR risk does not apply (2026-12-09)

- By: claude-opus-5.5 (implementer)
- S2.1 alone breaks the S2.2 test it replaces (`short_well_formed_document_is_empty_not_corrupt` asserted the old `NoChunks`), and `main` never gets a red commit, so S2.1–S2.3 land together.
- `chunking::strategy::tests::char_window_keeps_a_document_the_as_built_chunker_drops_entirely` documented the bug; it becomes `char_window_keeps_a_short_document_as_the_as_built_chunker_does` (both chunkers keep the same whole span).
- `strict_boolean::quoted_phrase_excludes_non_matching_documents` asserted that the bare (soft) term `relativity` returned exactly one file; its 30-character dense decoy was simply never indexed. The invariant SPEC-0010-R14/R61 make strict is the phrase exclusion, which the test now asserts, plus the top hit.
- PDF risk (Risks): OCR is scheduled only for a fast job that ended `ImageOnly` (`lanes.rs` `ocr_candidate_in`). A PDF with a tiny text layer was `Empty` before (no OCR) and is now indexed (no OCR), so OCR scheduling is unchanged; no test case needed.
- The stored-ZIP test writer moved from `tests/preview_api.rs` to `tests/common/mod.rs` so S2.3 reuses it (no new dependency).
- Smoke gate: runs in CI on the PR (`smoke-gate.yml`); the result goes in the closing Log line.

## Log

- 2026-12-08 — Claude Opus 5.5 session — root cause traced (two PoC length floors, format-agnostic; 39 vs 40 characters reproduced on PPTX/ODP/DOCX through `Engine::index_path`); plan written as a draft.
- 2026-12-09 — claude-opus-5.5 — approved by the maintainer in chat with the Q1/Q2 recommendations (D2); owner taken; next S1.1.
- 2026-12-09 — claude-opus-5.5 — S1.1 done: ADR-0090 written (Accepted on the maintainer's plan approval) and indexed; SPEC-0008 v0.22 adds R35 (Open), clarifies R8 and the `extract.chunk.*` row; spec index updated.
- 2026-12-09 — claude-opus-5.5 — S2.1–S2.3 done in one commit (D3): `chunk_text` whole-text fallback (property test proves byte-identity), `prepare_file` alphanumeric floor, end-to-end test over PPTX/ODP/DOCX/XLSX/TXT one-liners (fails on the old chunker: all five skipped). Smoke gate pending in CI on the PR.
- 2026-12-09 — claude-opus-5.5 — S3.1–S3.2 done: store meta key `short_document_backfill_v1` + candidate query (fast gen-0 job Skipped/Empty, no passage, non-image extensions); startup backfill re-enqueues them at the reconcile band. A skipped file's HardSkip coverage already bypasses the replay guard, so no signature change is needed. Both engine tests fail with the backfill call disabled. `backfill_does_not_requeue_textless_files_forever` is an integration test (SPEC-0008 R35 calls it unit; fixed in S4.1).
- 2026-12-09 — claude-opus-5.5 — S4.1 done, plan closed: CI on bgeneto/seeky#211 green, including the WP-1.8 smoke gate (sdc-smoke-v1, lexical) — the floor change held the gate. SPEC-0008-R35 Implemented (its last named test relabelled integration); spec index 34/35. CHANGELOG entry proposed in the PR description (AGENTS.md §4.6).
