# SPEC-0008 — Document extraction, language ID, and chunking

| Field | Value |
|---|---|
| Status | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029). v0.29 joins the two versions 0.26. v0.26 of `main` amends `R3`, `R4`, and `R36` (a file that cannot be read is not a damaged one; spreadsheets and images are read once more), plan `2026-12-25-spec-promised-tests`, to be reviewed with its pull request. v0.26 adds `R37` (what a reader can read reaches the index) and `R38` (a second recipe version for files without text), both `Open` ([ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation). v0.25 opens `R8` again: the name of a file without text does not find it yet, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation). v0.24 amends `R6` and `R33` (a class switch answers once it is durable; a background worker applies it), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation). v0.23 adds `R36` (per-format extraction recipe versions and the recipe pin, Implemented, ADR-0091). v0.22 adds `R35` (a document with alphanumeric text yields at least one passage; one-time `Empty` backfill) and clarifies R8's "no extractable text" and the `extract.chunk.*` row (ADR-0090, Accepted, maintainer, 2026-12-09, plan `2026-12-08-short-document-passages`). v0.21 adds OpenDocument Spreadsheet (`ods` -> `Ods`) and Presentation (`odp` -> `Odp`) to Appendix A/B, §2, §4.1, §5.1–§5.2, R2, R4, and Q5 (Accepted, maintainer, 2026-12-08, plan `2026-12-08-ods-and-odp-extraction`). v0.20 amends `R7` and adds `R34` (layered text encoding detection with format-aware header hints and `chardetng` + `encoding_rs`, ADR-0087, Implemented in Wave 2 of plan `2026-12-08-text-encoding-detection-and-backfill`). v0.19 adds `mhtml` and `mhtm` to Appendix A (`Document` -> `Html`) and documents RFC 2557 MHTML MIME unwrapping in Appendix B (Accepted, delegated: llm:gemini@revision-unavailable, 2026-12-08, ADR-0029). v0.18 removes `vhd` from Appendix A `Code` extensions (keeping `vhdl`) to eliminate Windows Virtual Hard Disk collisions (ADR-0079). v0.17 marks `R31` Implemented with its six named tests (Wave 3). v0.16 adds structured 5-family code extraction, expanded opt-in `Code` extensions (Appendix A/B), and `R31` code semantic distillation (ADR-0075, Open until Wave 3). v0.15 keeps the PoC `1200/200` window deployed until the chunking bake-off and smoke gate authorize the switch (ADR-0069); `structure-384-48` remains implemented and selectable, and `passages.heading_path` persists it when that profile is used. v0.14 selected `structure-384-48` as the target and recorded the heading path (ADR-0068); R25-R30 are Implemented. v0.13 moves R29's per-reason health breakdown into Settings › Advanced diagnostics (SPEC-0014-R36 v0.17, D-0220). v0.12 completes R29's health half for not-indexed files and makes OCR completion clear a stale partial row (D-0217) |
| Version | 0.31 ([ADR-0129](../adr/0129-a-new-ocr-model-does-not-read-pages-again.md), plan `2026-12-27-sumoocr-default`, step S1.5: R23), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.30 (plan `2026-12-27-economical-and-full-speed-modes`, step S3.2: R10, §4.5, §5.8), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.29 (`main` and the plan `2026-12-25-search-ranking` joined, 2026-12-27); 0.28 (R39, data files get no vector; plan `2026-12-25-search-ranking`, step S8.4), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation) |
| Owner | Maintainer |
| Phase / work packages | Phase 3 — WP-3.4, WP-3.5, WP-3.9, WP-3.10 |
| Crates touched | `seeky-extract` (extractors, normalization, language ID, chunker, OCR adapter contract), `seeky-core` (block, locator, chunk and error types), `seeky-store` (the `file_coverage` projection), `seeky-engine` (file classes, the code-indexing setting, pipeline integration), `seeky-desktop` (the partial label). **Not** `seeky-infer`: OCR transcription is WP-3.8/SPEC-0009's, and this spec only defines the value that wiring records. |
| Governing docs | [vision](../product/vision.md) P3, P5, P6, P8; [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0021](../adr/0021-no-generative-models-in-product.md); [ADR-0022](../adr/0022-permissive-license-gate.md); [ADR-0024](../adr/0024-source-code-indexing-opt-in.md); [ADR-0030](../adr/0030-lexical-engine-and-analyzer.md) (Proposed, lexical analyzer per component); [ADR-0058](../adr/0058-large-document-work-budgets.md) (per-format work budgets and bounded partial coverage); [architecture/overview](../architecture/overview.md) §1 (subsystem 2); [architecture/indexing](../architecture/indexing.md) §2.3, §2.4, §4; [methodology](../benchmarks/methodology.md) §2.5, §3.1, §5.3 |
| Benchmark gates | I1, I3, R3 (no regression with the new extractors); extraction text fidelity (report-owned threshold); fuzz-clean (CPU-hours); OCR gates only via SPEC-0009 |

## 1. Problem and goal

Everything Seeky ranks sits on top of extraction. If a PDF's reading order is
wrong, its headings are lost, or a spreadsheet's rows are flattened into one
blob, no embedder and no reranker can recover the meaning, the snippet cannot
point at the page, and the locator cannot open the file where the answer is. The
as-built PoC extracts a *single text blob* per file with regular expressions over
XML: it loses paragraph, heading, table, slide and sheet structure, it cannot
attach a locator to a passage, it indexes source code by default (audit A12), and
it has no budget for the fact that every parser reads untrusted input.

This spec defines the document-intelligence contract for Phase 3: **structured
blocks with kinds, locators and truthful offsets** for every supported document
class; one normalization pipeline whose offsets stay honest; a language
identifier that drives analyzers and evaluation slices; a token- and
structure-aware chunker whose boundaries are stable under edits and whose
embedding input carries the in-document heading path — never the file name; the
OCR provenance that names the engine of each recognized page; and the isolation, limits, fuzz budget and typed errors that make an
untrusted-input parser safe to ship.

**Done means:** for every supported format, a fixture yields the same block
kinds, locators and offsets on every platform; a result can open at the page,
slide, sheet cell or line it came from; a rename or move changes no embedding
input (I5 stays truthful); a malformed, encrypted, oversized or hostile file
produces a typed reason or an explicit partial result with coverage, never a
panic and never a silent partial index entry; and the
chunker's parameters are the ones the WP-2.10 bake-off selected, recorded in a
versioned chunking key.

## 2. Scope

- **In:** format detection and routing; structured extraction for TXT/MD/HTML/
  PDF/DOCX/XLSX/XLS/PPTX/ODT/ODS/ODP/RTF/EPUB/EML/MBOX plus the data and markup
  formats classified as documents (Appendix A); normalization and offset mapping;
  boilerplate marking; scanned-page detection, the OCR *provenance value*, the
  candidate threshold; language identification
  and the language metadata that evaluation and query analysis use; the chunker
  and the embedding-input recipe; the versioned chunking key; file classes and
  the ADR-0024 source-code opt-in; deadlines, memory caps, panic isolation, the
  extraction seam, fuzz targets; typed errors and privacy.
- **Out and owned elsewhere:** OCR engines, the OCR asset pack, OCR budgets
  O1–O4, **writing OCR text into passages, and OCR scheduling** (SPEC-0009 /
  WP-3.8 — this spec defines only the provenance value, and SPEC-0009-R20 says
  when a page is read again); per-passage/per-language analyzer
  *routing*, which would need more than one lexical component per text generation
  and is therefore deferred (ADR-0030 item 3(b), §7 Q15); storage rows, the
  `passages` table and `file_contents` (SPEC-0006, whose §4.2 comment delegates
  the `locator` and `heading_path` payloads to this spec); job scheduling, lanes,
  cache, reconcile (SPEC-0007); model sessions, tokenizers and parity
  (SPEC-0005); analyzer bake-off outcomes (WP-2.7); ranking down-weighting of
  boilerplate (WP-4.5); UI (SPEC-0014 v2).

## 3. Requirements (EARS)

Requirements are grouped by work package. The chunking requirements are
implemented in WP-3.4; their *parameters* are owned by the WP-2.10 bake-off and
their acceptance is a config change, never a spec edit.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| | **Structured extraction (WP-3.4)** | | |
| SPEC-0008-R1 | When an extractor reads a supported document, it shall return an ordered list of blocks, each carrying a kind, its text span in the extracted text, and a locator where the format has one, such that the spans are non-overlapping, strictly increasing, and inside the extracted text, and every non-whitespace character of the extracted text belongs to at most one block. | golden `blocks_have_ordered_disjoint_spans`; property `block_spans_are_monotonic_and_in_bounds` | Implemented (WP-3.4) |
| SPEC-0008-R2 | The extractor set shall produce blocks, locators and block kinds exactly as Appendix B specifies for TXT, MD, HTML, PDF, DOCX, XLSX/XLS, PPTX, ODT, ODS, ODP, RTF, EPUB, EML, MBOX, and the document-class data and markup formats of Appendix A. The names of characters of HTML 4.01 are read as the characters. | golden `format_goldens` (one fixture per format, Appendix B assertions; the PDF case runs under `hw-tests`); property `every_supported_format_has_an_extractor` (Appendix A × registry); unit `letters_written_by_name_are_read`; unit `the_preview_and_the_index_read_the_same_names`; unit `an_unknown_name_stays_as_it_is_written`; unit `the_table_of_names_is_complete_and_sorted`; unit `recipe_changes_are_the_documented_ones` | Implemented (WP-3.4; ODS/ODP v0.21) |
| SPEC-0008-R3 | The engine shall determine a file's format from its extension and, when the container is ambiguous or contradicts the extension, from its content; a mislabeled file shall be extracted with the detected format or refused with a typed `Unsupported`/`Malformed` error, and shall never be handed to the wrong parser. | unit `mislabeled_container_is_detected_or_refused_with_typed_error`; unit `pdf_renamed_to_docx_is_not_parsed_as_docx`; unit `a_spreadsheet_with_the_wrong_extension_is_read`; unit `the_format_of_an_unreadable_file_is_not_guessed` | Implemented (WP-3.4) |
| SPEC-0008-R4 | If a document is malformed, encrypted, or truncated, then the extractor shall return either a typed error or a partial result, and a partial result shall be allowed only where Appendix B allows it: page-level for a paginated PDF (failed pages listed in `PartialInfo::failed_pages`, kept only below `max_failed_page_ratio`) and record-level for MBOX (a malformed message counted in `PartialInfo::failed_messages`, the remaining messages kept, up to `max_failed_records`); an archive-container format (DOCX, XLSX, PPTX, ODT, ODS, ODP, EPUB) shall fail atomically rather than yield a partial document, and no case shall panic. A file that the system cannot read, as a whole or in part, shall be a typed `Io` in every format and never `Malformed`; content that was read and does not unpack shall be `Malformed` and never `Io`. | unit `malformed_pdf_keeps_readable_pages_and_lists_failed_ones`; unit `malformed_mbox_record_is_counted_and_the_file_continues`; unit `mbox_partial_is_refused_above_max_failed_records`; unit `broken_zip_container_is_a_hard_typed_error`; unit `encrypted_pdf_is_encrypted_not_empty`; unit `a_file_that_cannot_be_read_is_never_called_damaged`; unit `a_part_that_cannot_be_read_is_not_a_missing_part`; unit `a_system_error_is_found_behind_the_error_of_a_library`; unit `a_read_error_is_not_a_broken_image`; unit `a_container_that_does_not_unpack_is_damaged`; property `a_damaged_file_is_never_called_unreadable`; fuzz corpus `malformed_*` | Implemented (WP-3.4; ODS/ODP v0.21) |
| SPEC-0008-R5 | The normalizer shall apply Unicode NFC, collapse whitespace per the documented rules, rejoin words hyphenated across a PDF line break, and mark repeated page headers and footers as boilerplate, while keeping each block span and locator pointing at the original position; it shall never drop text silently: every non-whitespace character is either present in the normalized text or recorded in the normalization's offset map as an explicit deletion, and the only allowed modifications of characters are NFC recomposition and the hyphen join of §5.3, both of which are recorded in the map. | unit `normalization_preserves_the_raw_to_normalized_offset_map`; unit `pdf_line_break_hyphenation_is_rejoined_with_valid_offsets`; unit `repeated_page_header_is_marked_not_dropped`; property `every_character_is_preserved_or_recorded_as_a_deletion` | Implemented (WP-3.4) |
| SPEC-0008-R6 | The engine shall classify every supported file as a document or as source code using Appendix A as the single authoritative list; while the source-code setting is off (the default) it shall not extract, chunk, embed, or index a source file at all; turning the setting on shall enqueue the existing source files at background priority, and turning it off shall remove their entries. The switch shall answer once its value is persisted and live; one background worker shall do the enqueueing or the removal, the last value set shall win, removal shall take its paths from the store and never from the disk, no lane shall run a job of a class that is off, neither by itself nor batched with another file, and a sweep that a shutdown interrupts or that fails shall be finished by the next reconcile. | integration `code_files_are_not_indexed_when_the_setting_is_off` (counting extractor: zero calls); integration `enabling_code_indexing_enqueues_background_jobs`; integration `disabling_code_indexing_removes_the_entries`; integration `code_job_claimed_after_disabling_creates_no_row`; unit `class_toggle_returns_before_the_sweep`; unit `last_class_toggle_wins`; unit `interrupted_class_sweep_is_finished_by_the_next_reconcile`; unit `class_removal_batches_writes`; unit `class_removal_reaches_an_offline_root`; unit `jobs_of_a_disabled_class_never_reach_the_executor`; unit `companions_of_a_class_that_is_off_are_left_alone`; inspection: Appendix A is the only list | Implemented (WP-3.4 classification and the off-gate in `crates/seeky-engine/tests/extraction_wiring.rs`; WP-7.6 toggles and the lane gate in `crates/seeky-engine/tests/settings_surfaces.rs`; v0.24 background worker in `crates/seeky-engine/src/class_change.rs`). Until the worker finishes, a search can still return entries of a class that was just turned off |
| SPEC-0008-R7 | The extractor shall enforce a per-format input-size cap before reading past it — the engine shall apply that format's cap from §4.5 and no separate global byte guard — shall detect binary content before decoding it, and shall return `TooLarge` or `Binary` respectively; non-UTF-8 text shall be detected and decoded through the layered pipeline of `R34` (ADR-0087) before any lossy replacement, and any remaining unmappable sequences shall have their replacement count recorded in `ExtractionStats.lossy_replacements`, while a file that fails the binary test (NUL ratio or decoded C0/C1 control ratio) shall never become text. | unit `oversized_file_is_skipped_before_reading_past_the_cap`; unit `per_format_cap_replaces_the_global_guard`; unit `binary_content_is_rejected_not_lossily_decoded`; unit `mostly_text_with_few_bad_bytes_is_decoded_and_counted` | Implemented (ADR-0058 Phase 1; amended v0.20, ADR-0087) |
| SPEC-0008-R8 | When a document yields no extractable text, that is no alphanumeric character (empty file, punctuation-only file, image-only PDF, presentation of images; ADR-0090), the engine shall record its file row and filename entry with a typed reason (`Empty` or `ImageOnly`) so the file stays findable by name and the reason is visible in health, rather than dropping it silently. | integration `image_only_pdf_keeps_its_filename_entry_with_a_typed_reason`; unit `empty_file_is_recorded_once` | Implemented (WP-3.4; the search: ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0008-R9 | Extraction shall report per-file statistics — format, bytes read, characters extracted, block count, failed page count, duration — and shall expose no document text, file name, or path in any error, event, span, or statistic. | unit `extraction_stats_are_counts_and_sizes_only`; unit `extraction_errors_contain_no_sentinels` | Implemented (WP-3.4) |
| | **Hardening (WP-3.5)** | | |
| SPEC-0008-R10 | Every extraction shall run under a wall-clock deadline, a memory cap, and panic isolation. A pass that starts while the thread plan of the mode asks for EcoQoS (SPEC-0007-R77) shall have twice the deadline, because the same work takes longer there; a change of the mode during the pass shall change neither the cores and quality of service of the pass nor its deadline (v0.30, ADR-0127). A deadline that cannot return a cooperative partial result, a panic, or a memory overrun with no block that fits shall return the typed `Timeout`, `PanicContained`, or `MemoryLimit` error and keep the previous version; a successful extraction whose retained document or resident growth crosses the memory cap shall instead return a partial `Coverage::MemoryBudget` prefix (or the complete small result marked partial), so it is not a permanent skip. The engine shall continue with the next job in every case. | unit with fake clock `extractor_deadline_yields_timeout_and_keeps_the_previous_version`; unit `extractor_panic_is_contained_and_typed`; unit with fake allocator gauge `extractor_memory_cap_stops_extraction` (no block fits); unit `memory_spike_with_small_document_is_partial_not_skipped`; unit `memory_overrun_returns_partial_prefix`; unit `the_economical_place_gets_twice_the_time_for_a_file` | Implemented (WP-3.5, ADR-0058; v0.30) |
| SPEC-0008-R11 | Extraction shall sit behind a transport-agnostic seam so that the in-process implementation and a same-binary worker-process implementation are interchangeable, and the extraction conformance suite shall pass against both a real in-process extractor and a fake worker transport. | unit `extractor_conformance_passes_for_in_process_and_fake_worker`; inspection: no `seeky-engine` type names the transport | Implemented (WP-3.5) |
| SPEC-0008-R12 | The repository shall carry one `cargo-fuzz` target per format family, a committed seed corpus with malformed and truncated variants, a time-boxed CI run, and a recorded CPU-hour budget with a provisional default of 12 CPU-hours per format family per month fixed by the WP-3.5 report; a crash, abort, or untyped panic found by fuzzing shall block the release until fixed. | inspection `fuzz_targets_cover_every_format_family`; CI job report with the CPU-hour budget; corpus inspection | Open |
| SPEC-0008-R13 | Extraction shall be side-effect free with respect to the index: it returns a value and writes nothing, so a failed or cancelled extraction never leaves a partially indexed document. | unit `failed_extraction_leaves_no_partial_document`; inspection: no store handle in `seeky-extract` | Implemented (WP-3.4) |
| | **Language identification and analyzers (WP-3.9)** | | |
| SPEC-0008-R14 | The engine shall identify the language of a document and of each sufficiently long block with a native identifier (no neural runtime), returning a primary language tag with a confidence and `Unknown` below a documented threshold, deterministically, and shall never use the file name or path as evidence. | unit `language_id_detects_portuguese_and_english`; unit `short_block_is_unknown_not_guessed`; property `language_id_is_deterministic_and_path_independent` | Implemented (WP-3.4) |
| SPEC-0008-R15 | The engine shall record the document language and the language of every sufficiently long block: `ExtractedDocument.language` and `Block.language` (both optional guesses) are produced for every extraction, the document language is persisted through `files.language` (SPEC-0006 §4.2), a block language is extraction-time metadata used for the document vote and for evaluation tooling, and per-block persistence is out of scope in v1 because `passages` has no language column; the text generation shall keep exactly one lexical analyzer configuration (SPEC-0006 §4.3, ADR-0030 decision 1), so no requirement here selects a different analyzer per passage, and an unknown or unsupported language shall never prevent a passage from being indexed with the active analyzer. | unit `file_and_block_languages_are_recorded` (asserts `document.language` and `blocks[i].language` on a pt and an en fixture); inspection `passages_have_no_language_column`; unit `unknown_language_routes_to_the_neutral_analyzer`; unit `language_metadata_does_not_change_chunking_or_the_embedding_input` | Implemented (WP-3.4) |
| SPEC-0008-R16 | When the lexical analyzer configuration of the text generation changes, the engine shall create a new text generation whose lexical build key differs while every vector is reused from the embedding cache, so an analyzer change never re-embeds a passage. | integration `analyzer_change_rebuilds_lexical_only` (counting `TextEmbedder`: zero passages); unit `analyzer_config_is_part_of_the_lexical_build_key` | Implemented (WP-3.9) |
| | **Chunking (WP-3.4; parameters owned by WP-2.10)** | | |
| SPEC-0008-R17 | The chunker shall split a document into chunks that respect hard structure boundaries (page, slide, sheet section, code block, message), prefer paragraph and sentence boundaries, never cross a hard boundary unless a single block exceeds the token budget, never emit an empty chunk, and cover the text without gaps other than the configured overlap. | unit `chunk_never_crosses_a_page_or_slide_boundary`; unit `chunk_prefers_sentence_boundaries`; property `chunks_cover_the_text_without_gaps_beyond_overlap`; property `no_empty_chunks` | Implemented (WP-3.4) |
| SPEC-0008-R18 | Each chunk shall carry the in-document heading path of its position, the store shall persist it on the passage, and the embedding input shall be the heading path (when present) followed by the chunk text in the versioned format; the file name, folder path, extension, and any out-of-document metadata shall never appear in the embedding input. | unit `embedding_input_is_heading_path_then_text`; property `rename_and_move_never_change_the_embedding_input`; unit `document_without_headings_has_an_empty_heading_path`; engine `heading_path_enters_embedding_input_without_filename_or_path` | Implemented (WP-3.4; passage persistence v0.14) |
| SPEC-0008-R19 | Chunk boundaries shall be anchored to the chunk's own start: a chunk's end shall be chosen only from candidate boundaries at or after that start, never from the previous chunk's length, so that (a) an edit changes at most the chunk containing it and the chunk after it, and (b) appending text at the end of a document changes at most the final chunk and adds new chunks after it; the end-of-document backward merge of R22 is the single documented exception, and it may rewrite only the final chunk. | property `local_edit_changes_only_the_chunk_and_its_neighbour` (random edits; every other chunk's hash unchanged); property `appending_changes_only_the_final_chunk`; property `appending_preserves_every_chunk_before_the_final_one` | Implemented (WP-3.4) |
| SPEC-0008-R20 | The chunking key shall be derived from the chunk recipe alone and shall not include the embedding model, its revision, or its tokenizer revision, so a model swap re-embeds without re-chunking; the recipe shall include the estimator version, target, overlap and minimum size, the heading-path format version, the normalization version, and the per-file chunk cap. | unit `model_swap_does_not_change_the_chunking_key`; unit `chunking_key_changes_with_every_recipe_element`; unit `new_chunking_never_mutates_old_passages` | Implemented (WP-3.4) |
| SPEC-0008-R21 | The chunker shall budget with a documented, versioned token estimator and shall report only model-independent statistics — `ChunkStats` (chunk count, merged, capped, dropped characters) plus each chunk's own `token_estimate`; it shall not report an aggregate token estimate, and neither the chunker nor the chunking stats carry a truncation count, because the chunker is model-independent (R20); the active model's tokenizer validates at generation build time, and a passage above the model maximum is truncated by the manifest rule inside `seeky-infer` (SPEC-0005), which records the truncated count in its own telemetry; the truncated-passage fraction on the corpus shall stay under the threshold set by the WP-3.4 report. | unit `estimator_is_conservative_for_portuguese_and_english`; unit `chunker_reports_only_model_independent_stats` (counts and per-chunk estimates, no aggregate estimate, no truncation count); report gate (truncation fraction, measured from `seeky-infer` telemetry) | Implemented (WP-3.4) |
| SPEC-0008-R22 | The chunker shall merge blocks below the minimum size into a neighbouring chunk of the same section instead of emitting a fragment, shall cap a document at the configured maximum number of chunks with a deterministic truncation counted in `ChunkStats::capped` / `ChunkStats::dropped_chars`, and shall be deterministic for a fixed document and recipe. | unit `tiny_blocks_merge_into_neighbouring_chunks`; unit `oversized_document_is_capped_with_a_counted_reason`; property `chunking_is_deterministic` | Implemented (WP-3.4) |
| | **OCR provenance and the scanned path (WP-3.4; engines, packs, writing, and scheduling are SPEC-0009's / WP-3.8)** | | |
| SPEC-0008-R23 | The engine shall mark a page or document whose extractable text is below the configured threshold as an OCR candidate, and shall define the provenance value that WP-3.8 persists per file: engine identifier, engine revision, preprocessing version, and a per-page record with the page number and mean confidence when provided. (v0.31) Which record makes a page be read again is decided by SPEC-0009-R20 alone. Writing the transcribed text into passages, running OCR, and scheduling it are WP-3.8/SPEC-0009's and are not required here. | unit `scanned_page_is_marked_when_text_is_below_the_threshold`; unit `ocr_provenance_records_page_granularity` | Implemented (WP-3.4) |
| SPEC-0008-R24 | Where the OCR pack is absent, a scanned page shall produce no passages and the typed `ImageOnly` reason, which the pipeline records as a permanent skip — never a failure, never a retry, and never generated text; the ADR-0021 rule that only a verbatim transcription may ever enter the index is a **cross-spec constraint on SPEC-0009/WP-3.8** (whose inspection enforces it), not a mechanism this spec builds. | integration `scanned_page_without_the_pack_is_not_an_error_and_produces_no_text`; cross-spec constraint recorded for SPEC-0009's inspection | Implemented (WP-3.4) |
| | **Large-document work budgets (ADR-0058)** | | |
| SPEC-0008-R25 | When an extraction reaches a soft per-pass budget (`max_chars`, `max_pages_per_pass`, or the pass deadline), it shall stop at a block or page boundary and return a partial `ExtractedDocument` carrying a `Coverage` record (`complete`, indexed counts, optional totals, and a typed reason), rather than returning `TooManyChars` or `TooLarge`; a later pass shall continue at the next uncommitted range, and a file shall be complete only when every range and every vector is committed. | unit `over_budget_text_is_partial_with_a_counted_reason`; unit `over_budget_pdf_stops_on_a_page_boundary`; unit `soft_deadline_marks_partial_with_reason`; unit `memory_spike_with_small_document_is_partial_not_skipped`; unit `memory_overrun_returns_partial_prefix`; integration `partial_extraction_resumes_without_gaps_or_duplicates`; property `coverage_is_monotonic` | Implemented (ADR-0058; a native peak that cannot keep one block still returns the typed `MemoryLimit`) |
| SPEC-0008-R26 | When an enqueued supported file is a permanent skip (`Binary`, `Encrypted`, `TooLarge`, `Timeout`, `MemoryLimit`, `Corrupt`, `Panic`, or `Unsupported`) and no previous version exists, the engine shall commit a file row and a filename entry with empty content and the typed reason, so the file stays findable by name; an existing version shall not be replaced by a skip. | integration `oversized_new_file_keeps_filename_entry`; integration `existing_version_is_not_replaced_by_a_permanent_skip` | Implemented (ADR-0058 Phase 1; the search by name: ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0008-R27 | PDF extraction shall read only a bounded prefix for the `%PDF-` signature (R37 says where it may stand) and a bounded tail for the `/Encrypt` trailer hint, load the document from its path through PDFium, take encryption from PDFium's typed load error as the authority when PDFium is available, and record `bytes_read` from metadata; it shall never buffer the whole PDF in memory. | unit `pdf_probe_reads_only_a_bounded_prefix_and_tail`; inspection: `PdfExtractor` records `metadata.len()` and has no whole-file read | Implemented (ADR-0058 Phase 1) |
| SPEC-0008-R28 | A per-file chunk cap shall be derived from `max_chars` and the active recipe's effective stride, or disabled when `max_chars` is the binding budget; it shall never silently truncate lexical content below the extraction budget, and semantic work shall be bounded separately by the pipeline. | unit `derived_chunk_cap_covers_the_extraction_budget`; unit `chunk_cap_never_drops_lexical_content_below_the_extraction_budget` | Implemented (ADR-0058) |
| SPEC-0008-R29 | While a file has incomplete extraction or OCR coverage, the engine shall expose its typed `PartialReason` on every search hit and the persisted `Coverage` record on `Engine::document`; the channel coverage in `IndexStatus` shall carry the per-reason `files_truncated` breakdown; the desktop result row and preview shall render a localized English/Portuguese "partially indexed" label with that reason, and the Folders health panel shall show the partial count while the per-reason breakdown is rendered only in Settings › Diagnostics › Index (SPEC-0014-R36). A completed OCR pass shall make an image-only file's coverage complete, including a legacy `hard_skip` row whose OCR provenance says `ocred`; a partial OCR pass shall carry `ocr_page_budget`. For a file with no indexable content, the channel coverage shall carry a per-reason `files_skipped` breakdown keyed by the fast lane's typed `JobErrorKind`; the Folders health panel shall show the skipped count, and Settings › Diagnostics › Index shall name those reasons in English and Portuguese. A partial or skipped file shall never be displayed as complete. A complete hit or a legacy document without a coverage row shall keep the v1 payload shape, because both new fields are omitted when absent. | unit `partial_hit_carries_the_typed_reason`; store `file_coverage_round_trips_and_segment_merges` (the `DocumentView` projection and the per-reason health counts); store `coverage_groups_truncated_files_by_reason`; store `ocr_completion_makes_coverage_complete_and_repairs_a_stale_row`; store `coverage_counts_skipped_files_by_job_reason`; UI `partial_hit_shows_a_localized_badge_and_reason`; UI `preview_names_the_partial_reason_from_document_coverage`; UI `partial_reasons_are_counted_and_carry_localized_keys`; UI `health_panel_hides_reason_breakdown`; UI `skipped_reasons_are_counted_and_carry_localized_keys`; UI `health_reasons_are_localized_in_diagnostics`; `npm run i18n:check` | Implemented (ADR-0058 decision 9) |
| SPEC-0008-R30 | When a file's content is unchanged and a new pass would cover less than the stored version, the engine shall keep the stored passages and coverage and record the typed reason instead of replacing them; a changed file may replace the stale version with its new partial coverage. | unit `unchanged_lower_coverage_keeps_the_stored_version` | Implemented (ADR-0058 decision 10) |
| | **Structured code extraction and semantic distillation (ADR-0075)** | | |
| SPEC-0008-R31 | For `FileClass::Code`, the extractor shall preserve 100% of non-whitespace source text with `Line` locators (so lexical search, snippets, and preview remain complete) while classifying comments/docstrings as `Paragraph`, top-level/member declarations as `Heading`, and bodies as `Code`; in the semantic lane, the engine shall embed only passages carrying distilled semantic signal (in-document heading path, comments/docstrings, and declarations with identifier splitting, never the file name or path), skip pure-body passages without marking the file partial, and fall back to embedding passage 0 with identifier splitting when an entire code file yields no distilled passages. | unit `code_distillation_extracts_comments_declarations_and_splits_identifiers`; integration `code_distillation_skips_pure_body_passages_and_keeps_fts_searchable`; integration `uncommented_short_code_file_falls_back_to_first_passage_embedding`; property `code_embedding_input_never_contains_filename_or_path`; integration `code_semantic_backfill_marks_file_complete_when_body_passages_are_skipped`; unit `document_embedding_input_is_unchanged_by_code_distillation` | Implemented (Wave 3) |
| | **Zero-model document context enrichment (ADR-0077)** | | |
| SPEC-0008-R32 | For `FileClass::Document`, `seeky-extract` shall provide deterministic, zero-model document context helpers: locale-aware bilingual (`pt`/`en`) date normalization that suppresses secondary/due/expiration dates, CSV and pipe-delimited table header-cell linearization, and a bounded de-noised document-head builder that strips barcode runs, long numeric/transaction keys, and legal boilerplate without ever accepting or emitting file names, folder paths, or extensions (ADR-0077, R18). | unit `bilingual_date_normalizer_expands_numeric_dates_without_false_matches`; unit `table_linearizer_pairs_column_headers_with_row_cells`; unit `doc_head_builder_strips_barcodes_and_excludes_filename_or_path` | Implemented (ADR-0077) |
| | **Opt-in standalone image OCR (ADR-0078)** | | |
| SPEC-0008-R33 | Appendix A shall include `FileClass::Image` (`DocumentFormat::Image`) for `png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, and `bmp`, gated by `index.image_ocr` (default `false`); while off, image files shall not be enqueued, extracted, or indexed, and changing the setting shall follow R6's rules for a class switch; while on, `ImageExtractor` shall skip files below `ocr.image.min_bytes` (default 4,096) or below `ocr.image.min_side_px` (default 128 px) as `ExtractError::Empty` without scheduling OCR, refuse as `TooLarge` a file above `ocr.image.max_bytes` or a picture above `ocr.image.max_decoded_pixels` (SPEC-0009-R17), refuse malformed files as `Corrupt`, and hand eligible images to OCR as `ExtractError::ImageOnly`. The pages of a TIFF are SPEC-0009-R39's. | unit `image_extensions_classify_as_opt_in_image`; unit `too_small_image_is_skipped_before_ocr`; unit `oversized_image_returns_too_large`; unit `malformed_image_returns_corrupt_without_panic`; unit `eligible_image_returns_image_only`; integration `image_file_change_is_not_accepted_while_image_ocr_is_off`; unit `jobs_of_a_disabled_class_never_reach_the_executor` | Implemented (ADR-0078; the larger limit: ADR-0107, plan `2026-12-25-search-ranking`) |
| | **Layered text encoding detection (ADR-0087)** | | |
| SPEC-0008-R34 | When decoding text-class documents, `seeky-extract` shall apply a layered pipeline: (1) explicit BOM (`UTF-16LE`, `UTF-16BE`, `UTF-8`); (2) UTF-16-without-BOM prefix probe before the NUL-byte binary gate; (3) strict UTF-8 fast path (`std::str::from_utf8`) with zero detector overhead and `lossy_replacements == 0`; (4) bounded format-aware header hint probes (first ≤ 4 KiB: HTML `<meta charset>`/`Content-Type`, XML `encoding`, LaTeX `inputenc`/`!TeX encoding`, source coding cookies) resolved via `encoding_rs::Encoding::for_label`; (5) statistical detection via `chardetng` (up to 64 KiB, `allow_utf8 = false`, `WINDOWS_1252` fallback), also used when a declared hint produces replacements so the strictly lower-replacement decode wins; and (6) the decoded C0/C1 control-character binary gate (`> 2%` → `ExtractError::Binary`). Malformed or random bytes shall never panic. | unit `valid_utf8_takes_zero_replacement_fast_path`; unit `windows1252_portuguese_latex_decodes_accents_without_replacements`; unit `latex_inputenc_and_magic_comment_hints_select_declared_encoding`; unit `html_meta_charset_and_xml_encoding_hints_decode_legacy_pages`; unit `multilingual_legacy_encodings_shift_jis_gb18030_windows1251_decode_cleanly`; unit `wrong_declared_charset_falls_back_to_statistical_detector`; unit `utf16_without_bom_decodes_while_binary_nuls_remain_rejected`; property `malformed_and_random_bytes_never_panic_and_reject_binary` | Implemented (v0.20, ADR-0087) |
| SPEC-0008-R35 | When a document's extracted text contains at least one alphanumeric character, the fast lane shall index it with at least one passage: `prepare_file` rejects as `TooShort` (`Empty`) only text with no alphanumeric character, and the deployed `poc-v1` chunker, when its window loop emits no chunk, emits the whole trimmed text as one chunk, leaving its output for every document the old floor already chunked byte-identical (ADR-0090). A one-time startup backfill (`store_meta` key `short_document_backfill_v1`) shall re-enqueue, at background priority, the document-class files whose persisted skip reason is `Empty` (images excluded), and shall not run again. | unit `chunk_text_keeps_a_short_text_document_as_one_chunk`; unit `chunk_text_emits_nothing_for_punctuation_only_text`; property `chunk_text_is_unchanged_when_the_old_floor_kept_a_chunk`; unit `short_well_formed_document_is_indexed_and_textless_is_empty`; integration `one_line_office_documents_are_findable_by_their_words`; unit `short_document_backfill_candidates_select_empty_documents_only`; integration `short_document_backfill_reindexes_previously_empty_files_once`; integration `backfill_does_not_requeue_textless_files_forever` | Implemented (ADR-0090, plan `2026-12-08-short-document-passages`) |
| SPEC-0008-R36 | `seeky-extract` shall declare the extraction recipe version (`u32`, at least 1) of each `DocumentFormat` in an exhaustive table exposed through `ExtractionService::recipe_versions` (`None` for a format the build cannot extract); version 1 means the output of 0.7.3 and earlier builds; a change that alters any part of `ExtractedDocument` for unchanged input shall bump every affected format, and a recipe-pin test over one fixture per format shall fail when the output changes without a bump. The initial table set `docx`, `pptx` and `odt` to 2 and every other format to 1 (ADR-0091); R37 raised `rtf` to 2, and `pdf` to 2 for files without text; the larger pictures of SPEC-0009-R17 raise the images other than TIFF to 2 for files without text (ADR-0107). `xlsx`, `xls`, and all images were raised for every file, because 0.7.9 and earlier builds recorded a file that another program held as damaged; of the images this is the first change. So the versions of files with text and without are 2 and 2 for the spreadsheets, 1 and 2 for `pdf`, 2 and 3 for the images other than TIFF, and 3 and 4 for TIFF. R38 says how the versions follow from the list of changes of a format. | unit `every_document_format_has_a_recipe_version`; unit `recipe_changes_are_the_documented_ones`; unit `document_format_label_round_trips_through_parse`; unit `recipe_version_is_none_for_a_format_the_service_cannot_extract`; unit `guarded_extraction_delegates_recipe_versions`; integration `extract_recipe_pins_match_fixture_output`; integration `recipe_pin_rejects_an_output_change_without_a_bump` | Implemented (ADR-0091, plan `2026-12-08-extractor-recipe-versions`; version 2 of the images: ADR-0107, plan `2026-12-25-search-ranking`) |
| | **What can be read is read (v0.26, ADR-0106)** | | |
| SPEC-0008-R37 | A file whose text the build can read shall not be recorded as one without text. (a) The signature `%PDF-` may stand anywhere in the first 1,024 bytes of a PDF. (b) A PDF page whose text has no letter and no digit shall be an OCR candidate, however many other characters it has, and a PDF without a letter or digit on any page shall be `ImageOnly`, not `Empty`. (c) In RTF, what a group says (that its text is skipped, how many characters follow a `\u`, its code page) shall end with that group, so that a group which is not text, such as `{\*\generator …}` or a picture, hides nothing outside itself. (d) A negative number after `\u` is the character 65,536 above it, and two halves of a surrogate pair are one character. (a) and (b) are a change for files without text: a PDF without a letter or a digit has no passage (R35). A PDF with text in which single pages hold only signs keeps its text; that such a page is recognized too reaches it when the file changes, not with the update; (c) and (d) are one for every RTF (R38). | unit `a_pdf_with_bytes_before_its_signature_is_read`; unit `a_pdf_page_without_a_letter_is_a_candidate`; unit `a_marked_rtf_group_hides_only_itself`; unit `an_rtf_picture_hides_only_itself`; unit `rtf_characters_above_32767_are_right` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0008-R38 | `seeky-extract` shall declare, for each format, the list of its changes in order, each with a scope: every file, or only the files without text, that is without a passage in the committed version. The second scope is for a change that makes readable what was refused or without text before and leaves the output for all other files as it was. Version 1 is the output before the first change, and the n-th change makes version n + 1. Two versions follow from the list: the one for files with a passage is that of the last change for every file (the version of R36), and the one for files without a passage is that of the last change. A file shall be stamped with the second one, whatever the result is, and is stale when its stamp is below the one that holds for it; so a change for every file is above every stamp that was given before it. TIFF (`tif`, `tiff`) shall have a list of its own among the images. | unit `the_version_for_files_without_text_is_never_below_the_other`; unit `tiff_has_a_version_of_its_own`; integration `a_file_with_text_is_not_read_again_for_the_files_without`; integration `a_file_without_text_is_read_again_once`; unit `a_change_for_every_file_is_above_every_stamp_given_before`; unit `a_file_is_stamped_with_the_version_for_files_without_text`; unit `the_second_version_bypasses_the_guard_only_for_a_file_without_text`; integration `a_change_for_tiff_reads_no_other_image`; integration `stale_extractions_take_files_without_text_below_the_second_version` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0008-R39 | (ADR-0116) The extensions `json`, `jsonl`, `xml`, `yaml`, `yml`, `toml`, `csv`, `tsv`, and `log` shall be data files, in any case of their letters. The list shall stand once, beside the table of Appendix A, and every layer shall ask it there. A data file shall be read, cut into passages, and written to the full text as every other document of its format; it shall get no vector (SPEC-0007-R17, SPEC-0006-R81). | unit `every_data_extension_is_a_supported_document`; integration `a_data_file_gets_no_vectors`; `a_data_file_is_found_by_its_words_while_meaning_is_on` | Implemented (ADR-0116, plan `2026-12-25-search-ranking`) |

Status: `Open` → `Implemented` (code and its test merged; the WP is named, for
example `Implemented (WP-3.4)`) → `Verified` (benchmark gate passed; report
linked). The commit that implements or verifies a requirement updates its row;
the header status and the [specs index](README.md#index) follow (README rule 6).

## 4. Interfaces

Signatures are normative in shape; two independent implementers must produce
compatible types. **Crate placement is normative:**

- `seeky-core` (types and traits only, no parsers): `TextSpan`, `BlockKind`,
  `Block`, `DocumentFormat`, `FileClass`, `LanguageGuess`, `LanguageIdentifier`,
  `OcrProvenance`, `OcrPageRecord`, `PartialInfo`, `ExtractionStats`,
  `ExtractedDocument`, `ChunkRecipe`, `EstimatorId`, `Chunk`, `ChunkSource`,
  `HeadingRef`, `ChunkStats`, `ExtractError`, `ParseStage`, and the `Extractor`
  and `ExtractionService` traits.
- `seeky-extract`: `InProcessExtraction`, the extractor registry, every parser,
  the normalizer, the language-identifier implementation, the chunker, and the
  crate-internal `OffsetMap` that never leaves this crate.
- `seeky-engine`: the file-class filter and the `index.code_indexing` setting
  (SPEC-0007-R40), the pipeline wiring, and the OCR adapter that hands a
  `seeky_core::OcrTranscriber` to the extractor (WP-3.8).

`seeky-core` keeps its dependency limit (`serde` + `thiserror`, SPEC-0001-R14),
so parsing libraries stay in `seeky-extract`.

### 4.1 Extracted document

```rust
pub struct TextSpan { pub start: u32, pub end: u32 }   // chars into ExtractedDocument.text

pub enum BlockKind {
    Title, Heading { level: u8 }, Paragraph, ListItem, TableCell, Code,
    SlideTitle, SlideBody, SheetRow, MessageHeader, Caption,
    Boilerplate, Other,
}
pub struct Block {
    pub kind: BlockKind,
    pub span: TextSpan,
    pub locator: Option<Locator>,          // seeky-core::storage::Locator (Page | Slide | SheetCell | Line | Region)
    /// Per-block language guess for sufficiently long blocks; `None` when the
    /// block inherits the document language (shorter than `min_chars`) or the
    /// format carries no language evidence. Extraction-time metadata (R15).
    pub language: Option<LanguageGuess>,
}

pub enum DocumentFormat {
    PlainText, Markdown, Html, Pdf, Docx, Xlsx, Xls, Pptx, Odt, Ods, Odp, Rtf,
    Epub, Eml, Mbox, Csv, Json, Jsonl, Xml, Yaml, Toml, Rst, Log, CodeText,
    Image,
}
pub enum FileClass { Document, Code }        // persisted in SPEC-0006 `files.file_class`

/// Per-file provenance; `pages` is per page so a changed page is identifiable.
pub struct OcrPageRecord { pub page: u32, pub mean_confidence: Option<f32> }
pub struct OcrProvenance {
    pub engine_id: String, pub engine_revision: String,
    pub preprocessing_version: u32,
    pub pages: Vec<OcrPageRecord>,
} // WP-3.8 persists it per file (SPEC-0009's schema addition); this spec owns
  // its content, and SPEC-0009-R20 decides when a page is read again
pub struct PartialInfo {
    pub failed_pages: Vec<u32>, pub failed_messages: u32,
    pub coverage: Coverage,            // ADR-0058
}
pub struct Coverage {
    pub complete: bool,
    pub chars_indexed: u64, pub chars_total: Option<u64>,
    pub pages_indexed: u32, pub pages_total: Option<u32>,
    pub reason: Option<PartialReason>,
    pub next_char: Option<u64>, pub next_page: Option<u32>,
}

pub struct ExtractedDocument {
    pub format: DocumentFormat,
    /// The normalized text the store persists (SPEC-0006 `file_contents.text`);
    /// every block and chunk span indexes it in characters.
    pub text: String,
    pub blocks: Vec<Block>,
    pub language: Option<LanguageGuess>,
    pub partial: PartialInfo,
    pub ocr: Option<OcrProvenance>,
    pub stats: ExtractionStats,
}
pub struct ExtractionStats {
    pub bytes_read: u64, pub chars: u32, pub blocks: u32,
    pub pages: u32, pub failed_pages: u32,
    pub lossy_replacements: u32,   // invalid sequences decoded lossily (R7)
    pub joins: u32,                // hyphen joins and NFC rewrites recorded in the map
    pub duration_us: u64,
}
```

`ExtractedDocument.text` is authoritative: `passages.start_offset/end_offset`
(SPEC-0006 §4.2) index it in **characters**, not bytes, and `Block.span` and
`Chunk.span` use the same unit. The raw→normalized `OffsetMap` is a
`seeky-extract`-internal value used while normalizing so that a locator cannot
lie; it is consumed inside the normalizer and never appears in a returned type,
so there is no "strip step" for a caller to forget (review correction).

### 4.2 Extractors and the seam

```rust
pub struct ExtractInput<'a> {
    pub path: &'a std::path::Path,     // read-only; never logged, never stored
    pub format: DocumentFormat,
    pub class: FileClass,
}
pub struct ExtractLimits {
    pub deadline: std::time::Duration,
    pub max_input_bytes: u64,
    pub max_chars: u32,                // per pass (ADR-0058)
    pub start_char: u64,               // next text range
    pub start_page: u32,               // next one-based PDF page
    pub max_pages_per_pass: u32,       // per pass
    pub max_memory_bytes: u64,
    pub max_failed_page_ratio: f32,    // PDF partial tolerance
    pub max_failed_records: u32,       // MBOX record tolerance
}

pub trait Extractor: Send + Sync {
    fn format(&self) -> DocumentFormat;
    fn extract(&self, input: &ExtractInput<'_>, limits: &ExtractLimits,
               cancel: &CancelToken) -> Result<ExtractedDocument, ExtractError>;
}

/// The engine's only entry point: in-process or worker transport (R11).
pub trait ExtractionService: Send + Sync {
    fn extract(&self, input: &ExtractInput<'_>, limits: &ExtractLimits,
               cancel: &CancelToken) -> Result<ExtractedDocument, ExtractError>;
}
// InProcessExtraction lives in `seeky-extract` (registry, limits, gauge, and an
// injected `&dyn seeky_core::OcrTranscriber` used only by the WP-3.8 wiring);
// `WorkerExtraction` shares the trait (§7 Q2). This crate never depends on
// `seeky-infer` (SPEC-0001 §4.4), and OCR engines are SPEC-0009's.

pub enum ExtractError {
    Unsupported { format: DocumentFormat },
    Malformed { format: DocumentFormat, stage: ParseStage },
    Encrypted { format: DocumentFormat },
    TooLarge { limit_bytes: u64 },
    TooManyChars { limit_chars: u32, observed_chars: u32 },
    Binary,
    Empty,
    ImageOnly,
    Timeout { stage: ParseStage },
    MemoryLimit { limit_bytes: u64 },
    PanicContained,
    Cancelled,
    OcrUnavailable,
    WorkerExited { code: i32 },
    Io { kind: std::io::ErrorKind },
}
pub enum ParseStage { Open, Decode, Parse, Normalize, Chunk }
```

`ExtractError` is exhaustive and carries no message text (R9). `Empty` and
`ImageOnly` are *permanent skip* conditions, not failures: a file with no
extractable text is recorded with its filename entry and a reason, and is never
retried. `seeky-engine` maps every variant into `JobErrorKind` (SPEC-0007 §4.1):
`Encrypted`, `TooLarge`, `Binary`, `Empty`, `ImageOnly`, `Corrupt`, `Timeout`,
`MemoryLimit`, `Panic`, `Unsupported`, `Io`. `Timeout` and `MemoryLimit` are
deliberately permanent (a bounded retry would re-spend the whole deadline on the
same hostile file); a user can force a retry through a reindex, and §7 Q14
records the decision.

### 4.3 Language identification

```rust
pub struct LanguageGuess { pub tag: String, pub confidence: f32, pub unknown: bool } // BCP-47 primary subtag
pub trait LanguageIdentifier: Send + Sync { fn identify(&self, text: &str) -> LanguageGuess; }
```

`tag` is a primary language subtag (`pt`, `en`, `es`, …); a script is not a
language. The identifier is a native library (no ONNX session) and its
implementation is chosen at WP-3.9 (§7 Q7). The guess is metadata only: it
labels evaluation slices and drives query-side analysis; it never selects a
different per-passage analyzer, because the text generation has one lexical
configuration (SPEC-0006 §4.3, ADR-0030, R15).

### 4.4 Chunking

```rust
pub struct ChunkRecipe {
    pub format: u16,                   // 1
    pub estimator: EstimatorId,        // versioned estimator (§5.7)
    pub target_tokens: u32,
    pub overlap_tokens: u32,
    pub min_tokens: u32,
    pub heading_path_format: u16,      // 1
    pub normalization_format: u16,     // 1
    pub max_chunks_per_file: u32,
}
pub struct EstimatorId { pub name: &'static str, pub version: u16 }

pub struct Chunk {
    pub ordinal: u32,
    pub span: TextSpan,
    pub locator: Option<Locator>,      // the locator of the chunk's first block
    pub heading_path: Vec<HeadingRef>, // in-document only
    pub token_estimate: u32,
    pub text_hash: [u8; 32],           // blake3, lowercase hex when stored
    pub source: ChunkSource,
}
pub struct HeadingRef { pub level: u8, pub text: String }
pub enum ChunkSource { Extracted, Ocr }

/// Counters for every "counted" reason that the *chunker* owns (R22): a caller
/// never has to infer truncation from a shorter chunk list. Model-max truncation
/// is not here — the chunker is model-independent (R20/R21) and the count lives
/// in `seeky-infer`'s telemetry (D-0016).
pub struct ChunkStats {
    pub chunks: u32,
    pub merged_tiny: u32,
    pub capped: bool,               // the per-file cap was reached
    pub dropped_chars: u32,         // text after the cap, never indexed
}

pub fn chunk(doc: &ExtractedDocument, recipe: &ChunkRecipe, cancel: &CancelToken)
    -> (Vec<Chunk>, ChunkStats);
pub fn embedding_input(chunk: &Chunk, input_recipe_version: u16) -> std::borrow::Cow<'_, str>;
```

The **chunking key** is `blake3(canonical ChunkRecipe JSON)` and is computed in
`seeky-store` (SPEC-0006 §4.3: keys live there); `seeky-extract` returns the
canonical recipe, the store writes the `chunkings` row. `HeadingRef::text` is
in-document text and is part of the embedding input; it is persisted only inside
`passages.heading_path` (SPEC-0006 §4.2) and never appears in logs.

### 4.5 Configuration keys

Defaults are provisional; the owner column names the report or ADR that may
change one.

| Key | Default | Owner |
|---|---|---|
| `extract.deadline_ms` | 20000; twice that for a pass that starts under EcoQoS (R10) | WP-3.5, ADR-0127 |
| `extract.memory_cap_bytes` | 536870912 (512 MiB) | WP-3.5 |
| `extract.memory_cap_bytes.pdf` | 1073741824 (1 GiB; provisional) | ADR-0058 |
| `extract.max_chars_per_file` | 5000000 per pass (ADR-0058; a longer document continues from `Coverage::next_char`) | ADR-0058 |
| `extract.max_pages_per_pass` | 2000 (ADR-0058 target; Open) | ADR-0058 |
| `extract.max_bytes.pdf` | 536870912 (512 MiB; provisional) | ADR-0058 |
| `extract.max_bytes.office` / `.ebook` / `.mail` | 134217728 / 134217728 / 268435456 | WP-3.4 |
| `extract.max_bytes.text` | 33554432 | WP-3.4 |
| `extract.max_failed_page_ratio` | 0.2 (above → `Malformed`, not partial) | WP-3.4 |
| `extract.max_failed_records` | 256 (MBOX messages per file; above → `Malformed`, not partial) | WP-3.4 |
| `extract.binary.nul_ratio_percent` | 2 | WP-3.4 |
| `extract.language.min_chars` | 40 | WP-3.9 |
| `extract.language.confidence_floor` | 0.5 | WP-3.9 |
| `extract.chunk.*` | Deployed: `poc-v1`, 1,200 chars / 200 overlap, 40-char fragment floor; a document with alphanumeric text that no window keeps is one whole-text chunk (R35, ADR-0090). Target: `structure-384-48` (384/48/24, heading header on), selectable through `SEEKY_CHUNK_PROFILE` | ADR-0069 (defers the switch; ADR-0068 selected the target) |
| `extract.chunk.overlap_tokens` | 32 | ADR-0033 (WP-2.10) |
| `extract.chunk.min_tokens` | 24 | WP-2.10 |
| `extract.chunk.max_chunks_per_file` | derived from `max_chars_per_file` and the recipe stride (ADR-0058 target; the 2000 value is retired) | ADR-0058 |
| `extract.ocr.text_threshold_chars_per_page` | 40 | SPEC-0009 (WP-3.8) |
| `index.code_indexing` | `false` (ADR-0024) | WP-3.4 + WP-7.6 |

## 5. Behavior details

### 5.1 Detection and routing

1. Lowercase the extension; look it up in Appendix A.
2. Known signature check: `%PDF-` → PDF; `PK\x03\x04` → a ZIP container, then
   `[Content_Types].xml`/`mimetype` distinguishes DOCX/XLSX/PPTX/ODT/ODS/ODP/EPUB
   (ODF `mimetype` maps `application/vnd.oasis.opendocument.text` → ODT,
   `application/vnd.oasis.opendocument.spreadsheet` → ODS, and
   `application/vnd.oasis.opendocument.presentation` → ODP; when `mimetype` is
   absent, a bounded 4 KiB probe of `content.xml` checks for `<office:text>`,
   `<office:spreadsheet>`, or `<office:presentation>`, returning `Malformed` at
   the open stage if still ambiguous);
   `{\rtf` → RTF; `From ` at a record start with `\nFrom ` records → MBOX;
   `\xD0\xCF\x11\xE0` (OLE2) → legacy XLS.
3. If the extension and the signature disagree, the signature wins when it
   identifies a supported container; otherwise the file is `Malformed` for the
   extension's parser and is not handed to another parser (R3).
4. An extension that is not in Appendix A is never enqueued (SPEC-0007-R40
   filters ingress on this table); a file inside a watched root that changes to an
   unsupported extension is removed from the index like a deletion.

### 5.2 Per-format rules

Appendix B is normative for block kinds, locators, partial policy and known
limits. The rules that are not obvious from the table:

- **PDF.** Text per page through PDFium's text layer; reading order is whatever
  the library returns and is reported, not corrected by heuristics in v1
  (§7 R-c). A page with no text above the threshold is an OCR candidate (§5.4).
  An encrypted PDF returns `Encrypted`; there is no password flow in 1.0.
- **DOCX/ODT.** Paragraphs, list items, headings (style-derived level), table
  cells, and code-styled runs are separate blocks; the document body order is the
  OOXML/ODF body order, not the regex order of the as-built extractor. Headers and
  footers are `Boilerplate` at the start of their page, not interleaved.
- **XLSX/XLS/ODS.** One block per non-empty row (`SheetRow`) and `TableCell`
  blocks for the header row (row 0), locator `SheetCell { sheet, row, col: 0 }`;
  the sheet name is a `Heading { level: 1 }` at the top of the sheet and
  therefore the first element of the heading path; cached values are indexed,
  formulas' source text is not; hidden sheets are indexed (§7 Q11). For ODS,
  cell text comes from `text:p` display text with fallback to typed value
  attributes (`office:value`, `office:date-value`, `office:boolean-value`,
  `office:string-value`), and `table:number-columns-repeated` /
  `table:number-rows-repeated` advance bounded counters without materializing
  trailing or filler repeats.
- **PPTX/ODP.** Per slide: title (`SlideTitle`), body (`SlideBody`), list items
  (`ListItem`), inline tables (`TableCell`), and speaker notes (`Caption`);
  locator `Slide`. Hidden slides are indexed (§7 Q11). For ODP, `draw:page`
  elements in content order are slides numbered `1..n` (handout pages skipped),
  `draw:frame` with `presentation:class="title"` emits `SlideTitle`, and notes
  pages (`presentation:class="notes"`) attach `Caption` blocks to the slide
  named by `draw:page-thumbnail` page number (falling back to the notes page's
  ordinal when absent); a deck with no text returns `Empty` (matching PPTX).
- **HTML.** Visible text only: `script`, `style`, `noscript`, and comments are
  removed; headings become `Heading`, list items `ListItem`, table cells
  `TableCell`; `<title>` is `Title`.
- **Markdown.** ATX and setext headings, fenced code (`Code`), list items,
  block quotes (`Other`), tables (`TableCell`); the heading stack is the heading
  path.
- **EPUB.** Spine order; the navigation document and the NCX are excluded as
  navigation (not content); each spine item's headings extend the heading path
  (§7 Q9).
- **EML/MBOX.** Header fields (`Subject`, `From`, `To`, `Date`) are one
  `MessageHeader` block; the body prefers `text/plain`, converts a `text/html`
  body through the HTML rules, and never opens attachments (they are recorded as
  a counted skip, §7 Q8). MBOX splits at `From ` records; a malformed record is a
  counted failure, not a whole-file failure.
- **RTF.** A documented control-word subset (paragraphs, runs, headings by
  `\outlinelevel`, tables, `\uN` escapes, code pages); unknown control words are
  ignored, never emitted as text (§7 Q12).
- **Plain text, RST, log, code.** Line-based blocks; locator `Line`; a code file
  produces `Code` blocks and stays a single block per contiguous region.

### 5.3 Normalization

Applied in this order, once, before blocks are resolved into the final text:

1. Decode to Unicode (UTF-8 with a declared or detected code page; invalid
   sequences are counted, and a file that fails the binary test is `Binary`,
   R7).
2. NFC.
3. Line endings to `\n`; trailing whitespace removed; runs of spaces and tabs
   collapsed to one space (outside `Code` blocks).
4. De-hyphenation: `word-\nword` inside a paragraph joins to `wordword`
   (locale-independent); a hyphen that is real (followed by a space or a
   capitalized word) is kept. Joins are recorded in `offset_map`.
5. Repeated-header/footer detection: a line that recurs at the same relative
   position in ≥ 60 % of pages (≥ 3 pages) becomes a `Boilerplate` block. It
   stays in the text (offsets remain truthful) and is marked so indexing and
   ranking can choose to ignore it (§7 Q10).
6. Blank-line normalization (at most one between paragraphs).

The normalizer never deletes text without recording the deletion (R5): every
transformation is recorded in `offset_map`, which a property test asserts, and
NFC recomposition and the hyphen join are the only character-level changes it may
make.

### 5.4 Scanned path and OCR provenance

- A page (PDF) or document (image-only container) whose extractable text is
  below `extract.ocr.text_threshold_chars_per_page` is marked
  `ocr_candidate`; the mark is derived, not stored as a new column.
- With the OCR pack absent: no text, reason `ImageOnly`, file row and filename
  entry kept (R8, R24).
- **This spec stops at the provenance value.** WP-3.8/SPEC-0009 runs the
  transcriber, writes the text as passages with `source = 'ocr'`, and schedules
  OCR work below text work; this spec defines the `OcrProvenance` content and
  its per-page granularity, which lets WP-3.8 re-run only the pages whose
  content changed. When a page is read again is the rule of SPEC-0009-R20.
  Nothing in `seeky-extract` embeds, stores, or
  schedules.
- OCR text is verbatim transcription; no caption, summary, or description is
  ever produced (ADR-0021, R24). Engines, packs, writing, and budgets are
  SPEC-0009's.

### 5.5 File classes and the source-code setting

Appendix A maps every extension to `Document` or `Code`. The class is written to
`files.file_class` (SPEC-0006 §4.2). Behavior of `index.code_indexing`:

```text
  off (default) ──user on──► on     enqueue every Code file in every root at
     ▲                        │      background priority (SPEC-0007 band 4)
     │                        │
     └──user off──────────────┘      delete every Code file's rows and index
                                     entries; Documents untouched
```

The setting is durable and live when the switch answers. The work in the diagram
follows on one background worker (R6), because it grows with the index: on a
large one it takes minutes, and the caller holds a settings lock.

With the setting off, a `Code` file produces no extraction call, no passages, no
embeddings, and no filename entry (ADR-0024 decision 2). An unclassified file
(`file_class IS NULL`, e.g. after PoC migration) is classified at the next
reconcile before any extraction, so the setting is honored from the first scan.
The shell-side rule that a source file is revealed, never opened, is SPEC-0002
R7's and is not changed here.

### 5.6 Language identification

- Text used: the normalized text with `Boilerplate` blocks excluded; for a
  document shorter than `min_chars`, the guess is `Unknown`.
- Per block: blocks shorter than `min_chars` inherit the document language; they
  are never guessed independently (a 12-character heading is not evidence).
- Document language: confidence-weighted vote over eligible blocks; below the
  floor → `Unknown`.
- Determinism: no sampling, no randomness; the same text yields the same guess
  on every platform and run.
- **The guess is metadata, not an analyzer selector.** The text generation keeps
  one lexical analyzer configuration (SPEC-0006 §4.3, ADR-0030 decision 1), so
  the language labels evaluation slices (SPEC-0004) and informs query-side
  analysis; it never changes chunking, the embedding input, ranking weights, or
  which FTS table a passage goes to. Per-passage analyzer routing would need more
  than one lexical component per text generation and is deferred (§7 Q15).
- An `Unknown` or unsupported language never blocks indexing: the passage is
  indexed with the active analyzer.
- **An OCR'd document keeps its recorded language (1.0 decision, v0.4;
  [SPEC-0009](SPEC-0009-ocr-asset-pack.md) §7.1 A-5).** OCR adds passages, never
  a language: the document's `files.language` stays whatever extraction recorded
  for its text layer, which is `Unknown` when extraction could not identify it,
  and there is **no** second identification pass over OCR text in 1.0. The OCR
  path therefore runs no language identifier of its own (SPEC-0009-R15) and a
  page is attempted rather than guessed from. Re-identifying a document from its
  transcribed text is deferred to a later revision with its own requirement; it
  needs no index migration to add, because language is metadata and no passage
  or vector is keyed on it.

### 5.7 Chunking algorithm

Inputs: `ExtractedDocument` (blocks, spans, locators, heading stack) and
`ChunkRecipe`.

1. **Candidate split points.** Build the ordered block list. Hard boundaries:
   page change, slide change, sheet section change, message change, and a `Code`
   block's edges. Soft boundaries: paragraph ends and sentence ends (a
   deterministic Unicode sentence segmenter; abbreviations handled).
2. **Fill.** Walk blocks in order, accumulating sentence units until the
   estimate reaches `target_tokens`; close the chunk at the last soft boundary
   that fits, or at the hard boundary if one comes first. A single block larger
   than the budget is split at sentence boundaries; a single sentence larger than
   the budget is split at the last whitespace before the budget (counted).
3. **Overlap.** Repeat the trailing `overlap_tokens` of the previous chunk,
   starting at a sentence boundary, never crossing a hard boundary and never
   repeating more than half of the previous chunk. A hard boundary resets the
   overlap.
4. **Heading path.** A heading block closes the current chunk and starts the
   next one (so the heading's text is the chunk's first line and offsets stay
   verbatim). When a chunk starts, its `heading_path` is the stack of headings in
   scope; if the chunk's first block is itself a heading, that heading enters the
   stack for the chunks that follow but is left out of this chunk's path, so the
   embedding input never repeats it. A heading of the same or a deeper level pops
   everything at or below it before it is pushed.
5. **Minimum size.** A chunk below `min_tokens` merges forward into the next
   chunk of the same section, unless that would cross a hard boundary; at end of
   document it merges backward, which is the one operation that can rewrite the
   previously final chunk (R19, §7 F7). A short page is still indexed.
6. **Cap.** After `max_chunks_per_file`, the rest of the document is dropped and
   counted: `ChunkStats::capped`, `ChunkStats::dropped_chars` (never silently).
7. **Estimation.** `EstimatorId { name: "chars-per-token", version: 1 }`: a
   script-aware upper bound (Latin ≈ 3.2 chars/token, CJK ≈ 1.6, mixed = the
   weighted maximum), chosen to over-estimate so that truncation is rare. The
   active model's tokenizer is *not* used to place boundaries (R20); it validates
   at build time and a passage over the model maximum is truncated by the
   manifest rule inside `seeky-infer`, which records the count in its own
   telemetry and feeds the WP-3.4 report's truncated fraction (R21, D-0016). The
   chunker reports only model-independent stats (`ChunkStats`).
8. **Anchoring and determinism.** A chunk's **end** is chosen only from
   candidate boundaries at or after that chunk's own start; the previous chunk's
   length and end are never inputs to it. The overlap of step 3 copies the
   previous chunk's trailing text into the next chunk, so it *can* move where the
   next chunk's text starts, but it cannot move any chunk's end. No randomness,
   no absolute offsets, no document-length dependence, stable ordering.
   Therefore an edit can only change the chunk that contains it and the following
   one, and an append can only change the final chunk before adding new ones
   (R19) — with the backward merge of step 5 as the single documented exception.
   Every counted reason is reported in `ChunkStats`, so a caller never infers
   truncation from a shorter list.

**Embedding input (`heading_path_format = 1`).**

```text
<for each heading from outermost, one per line, prefixed by '#' × level>
<blank line>
<chunk text>
```

A document without headings yields exactly the chunk text. The file name, folder
path, extension, and document title outside the body never appear (ADR-0018,
P-rule "the filename/path is never part of the embedding input"). The format
version is part of `ChunkRecipe.heading_path_format` *and* of
`SpaceRecipe.input_recipe_version` (SPEC-0006 §4.3), so changing it creates a new
generation and a new cache key (SPEC-0007 R25).

### 5.8 Isolation and limits

- **Soft work budgets (ADR-0058, R25, Implemented).** `max_chars`,
  `max_pages_per_pass`, the pass deadline, and the memory cap are per-pass
  budgets. Reaching one stops at a block or page boundary, or keeps the largest
  prefix that fits, commits the text and passages produced so far with a
  `Coverage::Partial` record, and leaves the next range for a later pass. A
  `TooManyChars`/`TooLarge` permanent skip is reserved for a hard input cap;
  a soft budget never becomes a permanent skip. `MemoryLimit` remains only when
  not even one block fits. The file is complete only when every range and every
  vector is committed.
- **Hard input caps (ADR-0058, R7).** The per-format caps in §4.5 are checked
  before reading; the engine has no second global byte guard. A file over its
  format cap is a typed skip, and a new file still gets a file row and filename
  entry (R26).
- **Deadline.** Checked between pages, blocks, and files; the cooperative
  deadline stops the builder at 85% of the pass budget and returns a partial
  `Coverage::Deadline` document. The outer seam still returns `Timeout { stage }`
  when no partial result was produced. The budget covers one pass, not one job.
  A pass that starts while the indexing asks for EcoQoS has twice that time (R10).
- **Memory.** The extractor counts what it allocates through a gauge; the cap is
  per extraction. A successful document whose resident growth crosses the cap is
  marked `Coverage::MemoryBudget` and kept; a retained document over the cap
  keeps the largest prefix that fits and records the next range. `MemoryLimit`
  is returned only when no block can be kept, and the process is not trusted to
  reclaim that case silently. OS-level enforcement (rlimit/job object) is only
  required if a worker transport is adopted (§7 Q2).
- **Panic.** `catch_unwind` at the service boundary maps a panic to
  `PanicContained`; the FFI boundary to PDFium is the only place a foreign
  exception can escape, and it is audited there.
- **Cancellation.** The `CancelToken` is checked with the deadline; cancellation
  returns `Cancelled` and is never a failure (SPEC-0007 R12).
- **Side effects.** Extraction opens user files read-only and writes nothing
  (R13).

### 5.9 Errors and privacy

| Condition | Variant | Health / job outcome (SPEC-0007) |
|---|---|---|
| extension not supported / class off | not scheduled | — |
| container contradicts extension | `Malformed{Open}` or `Unsupported` | `skipped: Corrupt` or `skipped: Unsupported` |
| content that was read and is broken, such as a container that does not unpack | `Malformed` | `skipped: Corrupt` |
| encrypted PDF or archive | `Encrypted` | `skipped: Encrypted` |
| over the per-format input cap | `TooLarge` | `skipped: TooLarge`, file row + filename entry kept for a new file (R26) |
| over a soft character/page budget | partial `ExtractedDocument` with `Coverage` (ADR-0058, R25, Implemented) | `done` with a partial coverage reason, never a permanent skip |
| binary content | `Binary` | `skipped: Binary` |
| no text | `Empty` | `skipped: Empty`, file row + filename entry kept |
| image-only, no pack | `ImageOnly` | `skipped: ImageOnly`, file row + filename entry kept |
| deadline | `Timeout` | `skipped: Timeout` (permanent by decision, §7 Q14) |
| memory overrun, a block fits | partial `Coverage::MemoryBudget` (ADR-0058) | `done` with the partial reason, never a skip |
| memory cap, no block fits | `MemoryLimit` | `skipped: MemoryLimit` (permanent, §7 Q14) |
| panic | `PanicContained` | `skipped: Panic` |
| worker death | `WorkerExited` | `failed: Busy` then backoff (Q2) |
| the system does not let Seeky open the file | `Io` with this reason | `skipped: PermissionDenied` |
| the system cannot read the file, or a part of it, in every format. The pages of a PDF are read when they are used, so this can also end a PDF in the middle | `Io`, never a shorter text | transient (SPEC-0007 R10) |

A partial result is not an error: it is a success with `PartialInfo` populated
(PDF `failed_pages` below `max_failed_page_ratio`, MBOX `failed_messages` below
`max_failed_records`) and the affected spans absent from the text.

Spans: `extract.open`, `extract.decode`, `extract.parse` (format, pages, blocks),
`extract.normalize` (chars, joins, boilerplate runs), `extract.lang` (tag,
confidence), `extract.chunk` (chunks, tokens, capped, truncated), `extract.ocr`
(pages, engine id, revision). Forbidden in any span, error, event, or statistic:
document text, query text, file name, root or file path, data-directory path,
model file path.

## 6. Acceptance

### 6.1 Tests

Written first, hardware-free unless marked. Fixtures are synthetic or
redistributable (ADR-0022) and live in `crates/seeky-extract/tests/fixtures/`;
each format has at least one valid, one malformed, one truncated, and one
mislabeled fixture. PDF fixtures are small synthetic files (generated once by the
SDC renderer, SPEC-0004, and committed); every PDF golden test runs under
`hw-tests`, because PDFium is a provisioned library. All other formats are
hardware-free.

| Test | Layer | Requirements |
|---|---|---|
| `blocks_have_ordered_disjoint_spans`, `block_spans_are_monotonic_and_in_bounds` | golden / property | R1 |
| `format_goldens` (per Appendix B; the PDF case is `hw-tests`), `every_supported_format_has_an_extractor` | golden / property | R2 |
| `mislabeled_container_is_detected_or_refused_with_typed_error`, `pdf_renamed_to_docx_is_not_parsed_as_docx` | unit | R3 |
| `malformed_pdf_keeps_readable_pages_and_lists_failed_ones`, `malformed_mbox_record_is_counted_and_the_file_continues`, `mbox_partial_is_refused_above_max_failed_records`, `broken_zip_container_is_a_hard_typed_error`, `encrypted_pdf_is_encrypted_not_empty`, fuzz corpus | unit / fuzz | R4 |
| `normalization_preserves_the_raw_to_normalized_offset_map`, `pdf_line_break_hyphenation_is_rejoined_with_valid_offsets`, `repeated_page_header_is_marked_not_dropped`, `every_character_is_preserved_or_recorded_as_a_deletion` | unit / property | R5 |
| `code_files_are_not_indexed_when_the_setting_is_off`, `enabling_code_indexing_enqueues_background_jobs`, `disabling_code_indexing_removes_the_entries` + inspection | integration / inspection | R6 |
| `class_toggle_returns_before_the_sweep`, `last_class_toggle_wins`, `interrupted_class_sweep_is_finished_by_the_next_reconcile`, `class_removal_batches_writes`, `class_removal_reaches_an_offline_root` | unit | R6 |
| `jobs_of_a_disabled_class_never_reach_the_executor`, `companions_of_a_class_that_is_off_are_left_alone` | unit | R6, R33 |
| `oversized_file_is_skipped_before_reading_past_the_cap`, `per_format_cap_replaces_the_global_guard`, `binary_content_is_rejected_not_lossily_decoded`, `mostly_text_with_few_bad_bytes_is_decoded_and_counted` | unit | R7 |
| `over_budget_text_is_partial_with_a_counted_reason`, `over_budget_pdf_stops_on_a_page_boundary`, `soft_deadline_marks_partial_with_reason`, `memory_spike_with_small_document_is_partial_not_skipped`, `memory_overrun_returns_partial_prefix`, `partial_extraction_resumes_without_gaps_or_duplicates`, `coverage_is_monotonic` | unit / integration / property | R25 |
| `oversized_new_file_keeps_filename_entry`, `existing_version_is_not_replaced_by_a_permanent_skip` | integration | R26 |
| `pdf_probe_reads_only_a_bounded_prefix_and_tail`; inspection: `PdfExtractor` records `metadata.len()` and has no whole-file read | unit / inspection | R27 |
| `derived_chunk_cap_covers_the_extraction_budget`, `chunk_cap_never_drops_lexical_content_below_the_extraction_budget` | unit | R28 |
| `partial_hit_carries_the_typed_reason`, `file_coverage_round_trips_and_segment_merges`, `coverage_groups_truncated_files_by_reason`, `ocr_completion_makes_coverage_complete_and_repairs_a_stale_row`, `coverage_counts_skipped_files_by_job_reason`, `partial_hit_shows_a_localized_badge_and_reason`, `preview_names_the_partial_reason_from_document_coverage`, `partial_reasons_are_counted_and_carry_localized_keys`, `health_panel_hides_reason_breakdown`, `skipped_reasons_are_counted_and_carry_localized_keys`, `health_reasons_are_localized_in_diagnostics` | unit / store / UI | R29 |
| `unchanged_lower_coverage_keeps_the_stored_version` | unit | R30 |
| `code_distillation_extracts_comments_declarations_and_splits_identifiers`, `code_distillation_skips_pure_body_passages_and_keeps_fts_searchable`, `uncommented_short_code_file_falls_back_to_first_passage_embedding`, `code_embedding_input_never_contains_filename_or_path`, `code_semantic_backfill_marks_file_complete_when_body_passages_are_skipped`, `document_embedding_input_is_unchanged_by_code_distillation` | unit / property / integration | R31 |
| `valid_utf8_takes_zero_replacement_fast_path`, `windows1252_portuguese_latex_decodes_accents_without_replacements`, `latex_inputenc_and_magic_comment_hints_select_declared_encoding`, `html_meta_charset_and_xml_encoding_hints_decode_legacy_pages`, `multilingual_legacy_encodings_shift_jis_gb18030_windows1251_decode_cleanly`, `wrong_declared_charset_falls_back_to_statistical_detector`, `utf16_without_bom_decodes_while_binary_nuls_remain_rejected`, `malformed_and_random_bytes_never_panic_and_reject_binary` | unit / property | R34 (v0.20, ADR-0087) |
| `image_only_pdf_keeps_its_filename_entry_with_a_typed_reason`, `empty_file_is_recorded_once` | integration / unit | R8 |
| `extraction_stats_are_counts_and_sizes_only`, `extraction_errors_contain_no_sentinels` | unit | R9 |
| `extractor_deadline_yields_timeout_and_keeps_the_previous_version`, `extractor_panic_is_contained_and_typed`, `extractor_memory_cap_stops_extraction`, `memory_spike_with_small_document_is_partial_not_skipped`, `memory_overrun_returns_partial_prefix` | unit (fake clock/gauge) | R10 |
| `extractor_conformance_passes_for_in_process_and_fake_worker` + inspection | unit | R11 |
| `fuzz_targets_cover_every_format_family` + CI report + corpus | inspection / CI | R12 |
| `failed_extraction_leaves_no_partial_document` + inspection | unit | R13 |
| `language_id_detects_portuguese_and_english`, `short_block_is_unknown_not_guessed`, `language_id_is_deterministic_and_path_independent` | unit / property | R14 |
| `file_and_block_languages_are_recorded`, `unknown_language_routes_to_the_neutral_analyzer`, `language_metadata_does_not_change_chunking_or_the_embedding_input`; inspection `passages_have_no_language_column` | unit / inspection | R15 |
| `analyzer_change_rebuilds_lexical_only`, `analyzer_config_is_part_of_the_lexical_build_key` | integration / unit | R16 |
| `chunk_never_crosses_a_page_or_slide_boundary`, `chunk_prefers_sentence_boundaries`, `chunks_cover_the_text_without_gaps_beyond_overlap`, `no_empty_chunks` | unit / property | R17 |
| `embedding_input_is_heading_path_then_text`, `rename_and_move_never_change_the_embedding_input`, `document_without_headings_has_an_empty_heading_path` | unit / property | R18 |
| `local_edit_changes_only_the_chunk_and_its_neighbour`, `appending_changes_only_the_final_chunk`, `appending_preserves_every_chunk_before_the_final_one` | property | R19 |
| `model_swap_does_not_change_the_chunking_key`, `chunking_key_changes_with_every_recipe_element`, `new_chunking_never_mutates_old_passages` | unit | R20 |
| `estimator_is_conservative_for_portuguese_and_english`, `chunker_reports_only_model_independent_stats`; truncation fraction report (from `seeky-infer` telemetry) | unit / report | R21 |
| `tiny_blocks_merge_into_neighbouring_chunks`, `oversized_document_is_capped_with_a_counted_reason` (asserts `ChunkStats::capped`/`dropped_chars`), `chunking_is_deterministic` | unit / property | R22 |
| `scanned_page_is_marked_when_text_is_below_the_threshold`, `ocr_provenance_records_page_granularity` | unit | R23 |
| `scanned_page_without_the_pack_is_not_an_error_and_produces_no_text`; cross-spec constraint: SPEC-0009's inspection enforces ADR-0021's verbatim-only rule | integration / cross-spec | R24 |
| `a_pdf_with_bytes_before_its_signature_is_read`, `a_pdf_page_without_a_letter_is_a_candidate`, `a_marked_rtf_group_hides_only_itself`, `an_rtf_picture_hides_only_itself`, `rtf_characters_above_32767_are_right` | unit | R37 |
| `the_version_for_files_without_text_is_never_below_the_other`, `tiff_has_a_version_of_its_own`, `a_file_with_text_is_not_read_again_for_the_files_without`, `a_file_without_text_is_read_again_once`, `a_change_for_every_file_is_above_every_stamp_given_before` | unit / integration | R38 |

Golden extraction fixtures store the expected block list (kind, span, locator),
not a text snapshot only, so a structure regression fails the same way a text
regression does. Property tests use `proptest` with fixed seeds (AGENTS.md §6
Tests). No test asserts ranking quality; ranking is `seeky-bench`'s.

The v0.4 language decision adds no requirement ID: R15 already fixes the
language metadata the decision preserves, and the OCR path that must not add a
second identifier is SPEC-0009's. It is therefore verified where that path
lives — SPEC-0009-R15's
`unknown_language_is_attempted_and_left_unknown_without_a_second_identifier`
and its `inspection: one language identifier in the workspace`.

### 6.2 Benchmark gates

Budgets are provisional under methodology §5 until the "Locked budgets v1" ADR;
a gate means "meets the provisional target, or no regression outside the
confidence interval versus the named baseline".

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| Extraction fidelity (normalized edit similarity per format) | SDC rendered slice, `dev` | T1 CPU-only | post-change ≥ the as-built value measured **in the same WP-3.4 report**, within the CI; the floor for each format is fixed by that report and may only rise | WP-3.4 report (it measures both numbers) |
| I1 (changed file lexically searchable, ≤ 1 MB text) | `sdc-s` watcher workload, new extractors | T1 CPU-only | ≤ 2 s p95 after the watcher's debounce | B0 |
| I3 (initial semantic index of `sdc-s`) | `sdc-s` | T1 CPU-only | ≤ 30 min (stretch ≤ 10) | B2 |
| R3 (peak RSS with a 200-page PDF and an XLSX corpus) | **`sdc-m`** | T1 CPU-only | ≤ 1.75 GB (ADR-0064) | B2 |
| Fuzz-clean | per-format corpus | CI, time-boxed | 0 crashes, aborts, or untyped panics in 12 CPU-hours per format family per month (R12; provisional, fixed by the WP-3.5 report) | WP-3.5 report |
| Truncation fraction (report) | `sdc-s` | T1 CPU-only | ≤ the number the WP-3.4 report fixes; exceeding it is a chunking-key change plus a report | WP-3.4 report |
| Large-document probe (ADR-0058) | synthetic 259 MiB / 1,305-page text PDF and 200 MiB image-only scan | T1 CPU-only | full text extracted when under 5M chars; R3 peak RSS ≤ 1.75 GB (ADR-0064); no silent skip; report-owned | ADR-0058 report (pending) |
| O1–O4 | scanned slice | — | defined and owned by SPEC-0009, never here | SPEC-0009 |

The fidelity and truncation thresholds are **report-owned**: this spec fixes the
metric, the rule (never below the as-built value; the report measures baseline and
result on the same fixtures), and the owner of the number (the WP-3.4 report,
with WP-2.10 for chunking parameters). A threshold change is a config change with
a report, not a spec edit; a change to *what* fidelity means is a spec change.
R3 is at `sdc-m`, as methodology §5.3 defines it (review correction).

### 6.3 Inspection

- Appendix A is the only file-class and extension list in the workspace; the
  as-built `supported_ext` list is removed, not duplicated (R6).
- `seeky-extract` does not depend on `seeky-infer` or `seeky-store` (SPEC-0001
  §4.4); the OCR adapter receives a `seeky_core::OcrTranscriber` from the engine,
  and that wiring is WP-3.8's.
- Crate placement matches §4: types and traits in `seeky-core`, parsers,
  normalizer, language identifier and chunker in `seeky-extract`, no parser code
  in either of the other two.
- No per-passage analyzer selection exists: the text generation has one
  `BackendChoice` (SPEC-0006 §4.3), and no code chooses a tokenizer from a
  passage language (R15).
- No model ID, tensor name, dimension, or tokenizer revision appears in the
  extractor or chunker (P8); the token budget comes from `ChunkRecipe`.
- No generative model, caption, summary, or description path exists (ADR-0021).
- No `unsafe` outside an audited module; no `unwrap`/`expect` on parsed input,
  file I/O, or user data.
- `passages` has no language column and the file language is document-level only
  (R15); per-block language stays extraction-time metadata.
- `chunk()` carries no model-max truncation count: `ChunkStats` holds only the
  chunker's own reasons (R21).
- Every extractor is reachable through `Extractor`/`ExtractionService`, and the
  registry covers Appendix A exactly (a test builds the registry and compares).
- No extension list, parser, or chunking constant in `seeky-engine` or
  `seeky-store`; the class/extension gate itself is SPEC-0007-R40's and is
  implemented there.

## 7. Risks and open questions

**No blocking question remains after v0.3.** Q1 (model-independent chunking),
Q2 (in-process first), Q3 (PDF + MBOX partials), Q4 (taxonomy ownership), and Q13
(golden baseline) are resolved and record what changed; Q14/Q15 are recorded
recommendations. Q5/Q7 remain explicit licence deferrals to the WP-3.4/WP-3.9
briefs.

| # | Question or risk | Recommendation / proposed default | Owner, when | Blocking? |
|---|---|---|---|---|
| Q1 | **Chunking key vs the embedding tokenizer.** `indexing.md` §2.4 budgeted chunks "using the active embedding model's tokenizer", but ADR-0018 requires chunking before any model exists (lexical-first), and SPEC-0006 §7 Q7 shows that a tokenizer-dependent key forces a full re-chunk plus lexical rebuild when the first model arrives. | **Resolved:** model-independent chunking (R20), confirmed by the reviewer; `indexing.md` §2.4 is **corrected on the branches** (2026-11-29, D-0016) to a versioned script-aware estimator with build-time tokenizer validation and manifest truncation. A tokenizer-dependent key remains possible later as a new chunker version with its own generation. | Acceptance reviewer; correction landed | Resolved (D-0016) |
| Q2 | **In-process vs worker-process extraction.** Plan §13 defers this to "WP-3.5 fuzz evidence + ADR". A worker contains a native-library crash that `catch_unwind` cannot, at the cost of IPC, startup, memory, and a second process to supervise; `indexing.md` §2.3 permits a same-binary worker under a dedicated ADR, while ADR-0008 forbids a sidecar *service*. | **Resolved (D-0017):** ship **in-process** for WP-3.4/WP-3.5 behind the `ExtractionService` seam (R11), with deadline, memory cap, panic containment and per-format fuzzing; adopt a same-binary worker only if the WP-3.5 fuzz evidence shows an uncontainable crash, decided by ADR. | WP-3.5 report + ADR | Resolved (D-0017) |
| Q3 | **Partial-extraction policy.** A partial PDF can index unreadable or half-scanned documents; an atomic policy can lose a 400-page report to one broken page. SPEC-0006 §4.2 delegates the `locator`/`heading_path` payloads to this spec. | **Resolved (D-0017):** page-level partial for PDF below `max_failed_page_ratio` (0.2) **and record-level partial for MBOX** below `max_failed_records`, both via `PartialInfo` (R4); archive containers fail atomically. Locator JSON keys are Appendix B's; `heading_path` is `[{level, text}]`. | Acceptance reviewer; implemented WP-3.4 | Resolved (D-0017) |
| Q4 | **Block and locator taxonomy ownership.** New types in `seeky-core` must not drift from SPEC-0006's storage comment, and a `Message` locator (for MBOX) would be an additive variant. | **Resolved (D-0017):** types in `seeky-core`, taxonomy in Appendix B, additive changes are spec changes (R-d). v1 uses `Line` for non-paginated formats including EML/MBOX, so no `Locator` variant is added now; the SPEC-0006 §4.2 comment update is a follow-up, not a v1 change. | Acceptance reviewer; SPEC-0006 owner for the comment | Resolved (D-0017) |
| Q5 | **Parser and crate choices for the new formats (ODT, ODS, ODP, RTF, EPUB, EML, MBOX) and for structured DOCX/PPTX/XLSX.** The as-built code uses regexes over XML and `zip`/`calamine`/`pdfium-render`. | Prefer the existing permissive crates (`zip`, `calamine`, `pdfium-render`) plus hand-written OOXML/ODF/RTF subset parsers; no GPL/AGPL/NC parser. **v0.21:** the hand-written ODF subset parser (`formats/odf.rs` over `zip_support` + `xml`) now covers spreadsheets (`ODS`) and presentations (`ODP`) alongside `ODT`, with no new dependency. **The WP-3.4 brief must pin every added crate (MIME parser included) with its licence, a `deny.toml` review, and a `docs/benchmarks/candidates.md` entry before work starts** — "if its licence is confirmed" cannot survive into implementation (ADR-0022). | WP-3.4 brief / orchestrator (ADR-0022) | No (deferral is explicit) |
| Q6 | **Chunking parameters** (target/overlap/min) and their interaction with NPU static buckets. | **Resolved in v0.15:** `structure-384-48` (384/48/24, heading header on) is the selected target, but the deployed default remains the PoC `1200/200` window until the dense bake-off and smoke gate pass ([ADR-0068](../adr/0068-structure-aware-chunking-default.md), [ADR-0069](../adr/0069-defer-structure-chunking-default.md)); the estimator's conservatism keeps static-bucket truncation rare and counted. | Maintainer; ADR-0069 | Resolved (deferred switch) |
| Q7 | **Language-identifier library.** Candidates differ in accuracy on short text, size, and licence. | A native, permissive library chosen at WP-3.9 with a small accuracy check on the SDC pt/en slices, a size review, and the same licence/`candidates.md` pin the brief must record before work (Q5 rule). `Unknown` whenever confidence is low (R14). | WP-3.9 | No |
| Q8 | **EML/MBOX semantics:** which headers, body preference, attachments. | `Subject`/`From`/`To`/`Date` as one `MessageHeader` block; `text/plain` preferred, `text/html` converted; attachments never opened and counted as skipped. | WP-3.4 | No |
| Q9 | **EPUB order and navigation.** Spine order is reading order; the nav/NCX duplicates it. | Index the spine in order; exclude the nav document and NCX as navigation; headings extend the heading path per spine item. | WP-3.4 | No |
| Q10 | **Boilerplate: mark or drop?** Dropping text breaks offsets and can remove real content; keeping it pollutes passages. | Mark only (R5); ranking down-weights boilerplate passages (WP-4.5) and the chunker may treat a boilerplate block as a soft boundary. | WP-3.4 / WP-4.5 | No |
| Q11 | **Hidden sheets/slides and notes.** They are real content but invisible to a casual reader; indexing them can surprise. | Index hidden sheets and slides (marked in the heading path) and speaker notes; they are content the user created. Report the choice in the WP-3.4 report. | WP-3.4 | No |
| Q12 | **RTF scope.** RTF is a large format with embedded objects; a full implementation is out of proportion. | Documented control-word subset (paragraphs, runs, `\outlinelevel` headings, tables, `\uN`, code pages); embedded objects and images ignored and counted. | WP-3.4 | No |
| Q13 | **Golden-snapshot migration (was R-a).** New extraction and chunking necessarily change the passages the SPEC-0002 §5.5 / SPEC-0006-R23 golden snapshot contains, and both are **Accepted and Implemented**. Re-capturing it in a WP commit, or using SPEC-0003-R31 `--allow-config-change` (a smoke-gate mechanism), does not authorize changing a golden an Accepted spec requires. | **Resolved:** SPEC-0002 v1.2 §5.5 (spec version 0.6) now makes a snapshot a versioned baseline (`golden_baseline_version`) that an authorizing Accepted spec may re-capture in the same commit, with both snapshots in the diff, the authorizing requirement IDs, and a CHANGELOG row; the clause reads SPEC-0006-R23 as "unchanged within a baseline". Decision log D-0015 records it. So WP-3.4 re-captures once, with SPEC-0008 R1–R22 as the authorizing requirements; the `sdc-smoke` gate follows its own ADR-gated re-baseline, separately. | Maintainer / orchestrator with the spec owners | Resolved (D-0015) |
| Q14 | **Deadline and memory-cap outcomes are permanent.** A 200-page PDF that times out once is never retried, although the timeout may have been a transient scheduling hiccup. | Keep them permanent (`skipped`, SPEC-0007 §5.2) because a retry risks re-spending the whole deadline; expose the reason in health and let a user reindex to force a retry. Recorded here so the choice is reviewable; revisit with WP-3.5 data. | WP-3.5 | No |
| Q15 | **Per-passage/per-language analyzer routing.** R15 deliberately does not select an analyzer per passage: the text generation has one `BackendChoice` (SPEC-0006 §4.3), one FTS5 `tokenize=`. Real routing needs multiple lexical components per generation or a pre-analyzed terms column, and ADR-0030 item 3(b) makes it a prerequisite for Tantivy, not a 1.0 mechanism. | Defer to a later spec plus the SPEC-0006/ADR-0030 change; this spec records the language metadata that such a mechanism will need. Do not add a false requirement. | WP-2.7 owner / later spec | No |
| R-b | SDC fixtures may not exercise tables, hidden slides, or multi-column PDFs, making the fidelity gate weak. | The WP-3.4 report lists the fixtures it used per format and adds synthetic ones for tables, lists, hidden sheets and two-column PDFs (SPEC-0004 corpus changes belong to WP-1.3's owner). | WP-3.4 / WP-1.3 | No |
| R-c | PDF reading order for multi-column layouts is the library's, not the logical order; a heuristic can make it worse. | Report reading-order accuracy per format in the fidelity report; no heuristic in v1. A better extractor is a bake-off decision with a report. | WP-3.4 | No |
| R-d | A `Message` locator and a richer block taxonomy are likely to be wanted after MBOX lands. | Additive `seeky-core` variants plus a SPEC-0006 §4.2 comment update; no migration (the column is TEXT JSON). | Maintainer, after WP-3.4 | No |
| R-e | OCR lives behind an optional pack, so CI cannot exercise the real transcriber; a fake `OcrTranscriber` proves the contract, not the quality. | Contract tests use a fake; quality gates run in SPEC-0009's bake-off on hardware; the provenance test uses the fake's identity. | WP-3.5 / WP-3.8 | No |

### Review findings and where v0.3 fixes them

The first two delegated reviews rejected v0.1 and v0.2; this table is the response
so the re-reviewer can check each finding directly. Rows kept from v0.2 say so.

| Finding | Correction |
|---|---|
| F1 R15/R16 per-language analyzers have no mechanism | R15 records language metadata (now with `Block.language`) and states the one-analyzer-per-generation constraint (SPEC-0006 §4.3, ADR-0030); R16 is "when the lexical analyzer configuration changes"; §5.6 and Q15 record the deferral |
| F2 R23/R24 OCR writing and scheduling belong to WP-3.8 | R23 defines only the candidate threshold, per-page `OcrProvenance`, and the re-OCR comparison; R24 keeps the no-pack `ImageOnly` outcome; §5.4 says where this spec stops; `seeky-infer` is out of the crate list |
| F3 R4 vs MBOX partials | R4 allows page-level PDF **and** record-level MBOX partials, now bounded by `max_failed_records`, with `failed_messages` |
| F4 R5's property was false | Every character is preserved or recorded as a deletion; NFC and the hyphen join are named; §5.3 now says "never deletes text without recording the deletion" |
| F5 golden snapshot needs an amendment, not a flag | Q13 **resolved**: SPEC-0002 v1.2 §5.5 landed (D-0015) |
| F6 R3 row used `sdc-s` | §6.2 R3 row is `sdc-m` |
| F7 R19's locality was not implied by the algorithm | R19 and §5.7 step 8 state the anchoring rule and the end-merge exception; the overlap caveat is now explicit (it may move the next start, never an end) |
| PDF goldens not marked `hw-tests` | R2's row and §6.1 say so |
| "agreed CPU-hours" had no number | 12 CPU-hours per format family per month, provisional, fixed by the WP-3.5 report |
| Fidelity/truncation thresholds unmeasurable | §6.2: the report measures baseline and result on the same fixtures within the CI |
| Crate placement "unless stated" | §4 lists exactly what lives in each crate |
| "Counted" reasons had no counter | `ChunkStats { chunks, merged_tiny, capped, dropped_chars }` (model-max truncation is not here), `TooManyChars { limit_chars, observed_chars }`, `ExtractionStats::joins` |
| `Timeout`/`MemoryLimit` permanence unrecorded | §4.2, §5.9, Q14 |
| R6 vs SPEC-0007's gate | SPEC-0007-R40 owns it; §5.1/§6.3 cross-reference it |
| `DocText.offset_map` "not persisted" but public | The map is crate-internal; `ExtractedDocument.text` is a `String` |
| Licence deferrals too vague | Q5/Q7 require the brief to pin crate, licence, `deny.toml` review, and `candidates.md` entry |
| `OcrProvenance` granularity | `pages: Vec<OcrPageRecord>` |
| **B1 Q13 unresolved** | SPEC-0002 §5.5 v1.2 applied (versioned baseline, both snapshots in the diff, authorizing IDs, CHANGELOG row) and D-0015 recorded; Q13 is Resolved and the smoke-gate path stays separate |
| **B2 truncation count in the wrong layer** | `ChunkStats::truncated_passages` removed; R21 says the manifest truncation happens inside `seeky-infer`, whose telemetry feeds the WP-3.4 report's fraction; the chunker only estimates; test `chunker_reports_only_model_independent_stats`; no SPEC-0005 change (D-0016) |
| **B3 R15 had no per-block language field** | `Block.language: Option<LanguageGuess>` added; R15 states that document language is persisted (`files.language`) while block language is extraction-time metadata (no `passages` column), with `file_and_block_languages_are_recorded` and `passages_have_no_language_column` |
| R4 missing `max_failed_records` | Added, with `mbox_partial_is_refused_above_max_failed_records` |
| R24's ADR-0021 inspection was ours | Stated as a cross-spec constraint on SPEC-0009/WP-3.8 |
| Q1's `indexing.md` correction missing | Landed on the branch (§2.4) and recorded in D-0016 |

### Document conflicts noted while drafting

Per AGENTS.md §2 these are reported, not silently resolved. Items 1–3, 5, and 6
were confirmed by the first reviewer (2026-11-29) and are kept for the record.

1. **Chunking tokenizer (Q1) — confirmed.** `indexing.md` §2.4 says
   "token-budgeted using the active embedding model's tokenizer"; ADR-0018 and
   SPEC-0006 Q7 require chunking before a model exists. This spec refines the
   architecture sentence, and the correction lands with acceptance.
2. **Source-code default.** The as-built `supported_ext` in
   `crates/seeky-extract/src/extract.rs` accepts source files and therefore
   indexes them by default, contradicting ADR-0024 decision 2 (audit A12).
   Appendix A is authoritative and the as-built list is replaced in WP-3.4; A12
   closes there.
3. **ADR-0024's "authoritative list lives in SPEC-0008" — confirmed.** Appendix A
   reproduces ADR-0024's code list verbatim and classifies the data/markup
   formats as documents; it additionally treats `rst` and `log` as documents,
   which ADR-0024 does not name but its principle ("markup and data formats are
   documents") covers. A spec change, not an ADR change.
4. **Locator/heading-path payloads.** SPEC-0006 §4.2 fixes the columns and their
   JSON *shape* in a comment and delegates the content to this spec; Appendix B
   defines the keys (`page`, `slide`, `sheet`/`row`/`col`, `line`, `region`) and
   `heading_path` as `[{level, text}]`. No SPEC-0006 requirement changes.
5. **Golden snapshot (Q13) — resolved.** SPEC-0002 §5.5 was amended (v1.2,
   spec version 0.6) to make a snapshot a versioned baseline that an authorizing
   Accepted spec may re-capture in the same commit, with both snapshots in the
   diff and the authorizing requirement IDs; it reads SPEC-0006-R23 as
   "unchanged within a baseline". Decision log D-0015 records it. Not a WP note
   and not the smoke-gate flag.
6. **Extraction fidelity has no lettered budget — confirmed.** The methodology
   defines the *metric* (§3.1) but no gate ID; this spec makes it a report-owned
   threshold under the methodology §5 provisional rule and does not invent a
   locked budget.
7. **Analyzer count (Q15).** `ADR-0030` decision 1 keeps one FTS5 `tokenize=`
   per lexical component, and `indexing.md` §2.3/§2.4 speak of language-aware
   analyzers per document. This spec resolves the tension by making language a
   recorded label, not a per-passage analyzer selector, until a per-language
   mechanism is accepted.
8. **OCR ownership.** `indexing.md` §2.3 describes OCR adding text to the index;
   the plan puts `OcrEngine` integration and provenance storage in WP-3.8. This
   spec keeps only the value and the rule and defers the mechanism (R23/R24).

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.31 | 2026-12-27 | R23: the comparison of the provenance goes, because SPEC-0009-R20 alone decides when a page is read again, and the engine does not count there ([ADR-0129](../adr/0129-a-new-ocr-model-does-not-read-pages-again.md)). No code used the function |
| 0.30 | 2026-12-27 | R10: a file gets twice the time while indexing runs on efficient cores, so that nobody loses a file to save energy ([ADR-0127](../adr/0127-a-slower-core-gets-more-time-for-a-file.md), plan `2026-12-27-economical-and-full-speed-modes`, step S3.2, D8). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.29 | 2026-12-27 | `main` and the plan `2026-12-25-search-ranking` are joined. Both had a version 0.26. R36: the images have the change of `main` first, then the one of ADR-0107 |
| 0.28 | 2026-12-26 | R39: data files and their list (plan `2026-12-25-search-ranking`, step S8.4, [ADR-0116](../adr/0116-data-files-are-found-by-their-words.md)). |
| 0.27 | 2026-12-26 | **A large picture is read, not refused ([ADR-0107](../adr/0107-a-page-that-is-too-large-is-made-smaller.md), plan `2026-12-25-search-ranking`, step S2.20), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation).** R33: the filter before recognition refuses a picture above `ocr.image.max_decoded_pixels`, not above the pixels that the recognizer gets. R36: the images other than TIFF get version 2 for files without text |
| 0.26 | 2026-12-26 | **What can be read is read ([ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1).** Adds R37 (a PDF whose signature does not stand first, a PDF page without a letter, and an RTF text after a marked group are read) and R38 (one list of changes for each format, from which a second version for files without text follows, so that a repair of refused files does not read every other file again), both `Open` until their steps. R36 points to it. R26 says what is not done yet, as R8 does |
| 0.25 | 2026-12-26 | R8 is open again. The test that it names was written in plan `2026-12-25-search-ranking`, step S1.10, and fails: a file without text has its row, its entry, and its reason, and a search for its name does not find it. Step S2.3 repairs it |
| 0.26 | 2026-12-26 | **A file that cannot be read is not a damaged one (plan `2026-12-25-spec-promised-tests`, step S2.15).** R4 and §5.9: when the system cannot read a file, the error is `Io` in every format, also for spreadsheets and images, which were called damaged; a container that does not unpack is `Malformed`, and was called unreadable. R3: a spreadsheet is opened by its content, not by its extension. R36: `xlsx`, `xls`, and `image` go to recipe version 2, so that the files with the wrong reason are read once more. §5.9: a PDF whose file cannot be read any more is not a shorter or a broken document, and access that is denied has a reason of its own. Version 0.25 belongs to plan `2026-12-25-search-ranking` |
| 0.24 | 2026-12-23 | **Class switches answer at once (plan `2026-12-22-large-index-responsiveness`, step S1.4).** Amends R6 and R33: the source-code and image switches answer once their value is persisted and live, and one background worker enqueues or removes the files. The last value wins, removal reads the store instead of walking the disk (so it also reaches unreadable folders and offline roots), several files share one transaction, and the lane gate now covers images as well as code, and files embedded together with another one. |
| 0.23 | 2026-12-09 | **Extraction recipe versions (plan `2026-12-08-extractor-recipe-versions`, step S1.2, ADR-0091).** Adds R36 (`Open`): one recipe version per format, the bump rule, and the recipe pin; initial table `docx`/`pptx`/`odt` = 2. R36 is `Implemented` (plan step S5.2). |
| 0.22 | 2026-12-09 | **Short-document floor (plan `2026-12-08-short-document-passages`, step S1.1, ADR-0090).** Adds R35 (Implemented in S2.1–S3.2; smoke gate held): `Empty` means no alphanumeric text; the `poc-v1` chunker emits a short document whole when no window survives its 40-character floor, byte-identical otherwise; a one-time `short_document_backfill_v1` re-enqueues `Empty`-skipped document-class files. R8 says what "no extractable text" means, and the §4.5 `extract.chunk.*` row names the floor. |
| 0.21 | 2026-12-08 | **ODS and ODP extraction (plan `2026-12-08-ods-and-odp-extraction`, step S1.1).** Adds `ods` (`Document` -> `Ods`) and `odp` (`Document` -> `Odp`) to Appendix A/B, §2, §4.1, §5.1–§5.2, R2, R4, and Q5 with the 128 MiB office input cap, atomic archive-container failure, content-first ODF mimetype/root detection, and hand-written ODF subset parsers over `zip_support` + `xml` (no new dependency). |
| 0.20 | 2026-12-08 | **ADR-0087 accepted (plan `2026-12-08-text-encoding-detection-and-backfill`, step S1.1).** Amends R7 and adds R34 (`Open` until Wave 2; renumbered from plan draft R32 because R32/R33 were already assigned to ADR-0077/ADR-0078): layered text encoding detection with explicit BOMs, UTF-16-without-BOM probe, zero-overhead UTF-8 fast path, bounded format-aware header hints (HTML/XML/LaTeX/coding cookies), `chardetng` + `encoding_rs` fallback with hint validation, and preserved binary rejection. |
| 0.19 | 2026-12-08 | **MHTML/MHTM extraction (plan `2026-12-08-mhtml-extraction`, step S1.1).** Adds `mhtml` and `mhtm` to Appendix A (`Document` -> `Html`, keeping the 32 MiB cap) and documents RFC 2557 MHTML MIME unwrapping in Appendix B (skipping non-HTML subresources before transfer decoding; `Subject` title fallback). |
| 0.18 | 2026-12-07 | **ADR-0079 accepted (plan `2026-12-07-indexing-exclusions-and-hidden-files`, step S1.2).** Removes `vhd` from Appendix A's opt-in `Code` extensions to avoid colliding with Windows Virtual Hard Disk images; `vhdl` remains supported for VHDL source files. |
| 0.17 | 2026-12-06 | **R31 implemented (plan `2026-12-06-code-extraction-and-semantic-distillation`, Wave 3).** Deterministic `distill_code_embedding_input` and `split_identifiers` in `seeky-extract`; the semantic lane embeds only comments/docstrings, declarations, and the in-document heading path, skips pure-body passages without marking the file partial, applies the passage-0 fallback for an uncommented file, and the backfill/coverage queries treat a completed code file as complete. `FileClass::Document` inputs and vectors are unchanged. |
| 0.16 | 2026-12-06 | **ADR-0075 accepted (plan `2026-12-06-code-extraction-and-semantic-distillation`).** Expands Appendix A's opt-in `Code` extension list with common languages fitting the five lightweight lexical families (including `.m` with a first-line Objective-C vs MATLAB/Octave heuristic and `.mm`); updates Appendix B's `CodeText` row to emit `Heading{level}`, `Paragraph`, and `Code` blocks; adds `SPEC-0008-R31` (Open until Wave 3) for deterministic code semantic distillation with passage-0 fallback. `FileClass::Document` is unchanged. |
| 0.15 | 2026-12-05 | **ADR-0069 accepted (plan `2026-12-05-sota-vector-and-storage-engine`).** The deployed default stays the PoC `poc-v1` 1,200/200 character window; `structure-384-48` remains implemented and selectable through `SEEKY_CHUNK_PROFILE`, with `passages.heading_path` persisted when that profile is used. The WP-1.8 smoke gate measured a 2.33-point nDCG@10 drop (concentrated in `filename_partial`) when the structure default was switched before S5.2, so the switch returns to the benchmark gate. §4.5 and Q6 follow. |
| 0.14 | 2026-12-05 | **ADR-0068 accepted (plan `2026-12-05-sota-vector-and-storage-engine`).** The selected target is the structure-aware `384/48` recipe with the heading header and chunking key `structure-384-48`; `passages.heading_path` persists the path and the embedding input carries it. §4.5 and Q6 follow. |

| 0.13 | 2026-12-04 | **R29 display location amended (D-0220).** The Folders health panel keeps the partial and skipped counts, but the per-reason breakdown moves into Settings › Advanced diagnostics (SPEC-0014-R36 v0.17), because the warning-coloured reasons made a healthy index look broken. The result row and preview still render the localized partial label and reason. The two old Folders rendering tests are replaced by `health_panel_hides_reason_breakdown` and `health_reasons_are_localized_in_diagnostics`; no engine, store, or payload change. |
| 0.12 | 2026-12-03 | **R29 not-indexed half and OCR completion (D-0217).** `ChannelCoverage` gains `files_skipped`/`skipped_reasons` for files with no indexable content; the Folders health panel renders the localized "not indexed" line. An OCR-completed file's coverage reads complete even when a legacy `hard_skip` row remains, and a partial OCR pass carries `ocr_page_budget`. Adds the store and UI tests named in R29. No locked budget changed. |
| 0.11 | 2026-12-03 | **R29 health half (D-0216).** `ChannelCoverage` gains `truncated_reasons`, a per-reason breakdown that sums to `files_truncated`; the Folders health panel renders the count and the localized reasons. Adds the store and UI tests named in R29. No locked budget changed. |
| 0.10 | 2026-12-03 | **ADR-0058 decisions 9-10 (D-0216).** Adds R29-R30. A partial search hit now carries `partial_reason`, and `Engine::document` exposes the persisted `Coverage`; the desktop result row and preview render a localized English/Portuguese label with the reason, while complete/legacy payloads are unchanged. An unchanged file is never replaced by a lower-coverage pass. No locked budget changed. |
| 0.9 | 2026-12-03 | **ADR-0058 memory path (D-0215).** R25 is Implemented: a successful extraction whose resident growth crosses the cap is kept and marked `Coverage::MemoryBudget`; an over-budget retained document keeps the largest prefix that fits and records the next range; `MemoryLimit` remains only when no block fits. R10 is amended accordingly and names the two new memory tests. No locked budget changed. |
| 0.8 | 2026-12-03 | **ADR-0058 accepted (D-0213).** Adds R25-R28: soft per-pass budgets with `Coverage` instead of `TooManyChars` skips, filename entries for permanent skips, lazy PDF probing, and a derived chunk cap. Raises the provisional PDF input cap to 512 MiB and the PDF memory budget to 1 GiB, and records the 5M/2,000/derived targets. R7 now states that the engine applies the per-format cap and no global byte guard. R7/R26/R27/R28 are Implemented; R25's character/page/deadline ranges are Implemented and its memory half remains Open. |
| 0.7 | 2026-12-01 | Traceability (audit C-S4): R15 names the existing test `unknown_language_routes_to_the_neutral_analyzer` (`crates/seeky-store/tests/language_routing.rs`) instead of the unwritten `unknown_language_still_indexes_with_the_active_analyzer`, and the inspection `passages_have_no_language_column` is now written (`crates/seeky-store/tests/schema.rs`); no requirement text changes |
| 0.7 | 2026-12-01 | R6 records where its named tests live and the lane gate that makes the off setting hold for a job an earlier enabled session queued: `code_job_claimed_after_disabling_creates_no_row` in `crates/seeky-engine/tests/settings_surfaces.rs`, where the two toggle tests are (the WP-3.4 note named the wrong file); the status note also states the SPEC-0007 §7 Q11 limit of the removal. The requirement text is unchanged. |
| 0.6 | 2026-11-30 | Appendix A gains 59 light-markup, subtitle, calendar/contact, and text-data extensions routed to existing text extractors (maintainer decision, D-0140); no new format or extractor; tests `light_markup_and_text_data_extensions_are_documents`, `binaries_archives_and_media_are_never_classified` |
| 0.5 | 2026-11-29 | §4.5's provisional chunking recipe moves from `target_tokens = 384` / `overlap_tokens = 48` to the [ADR-0033](../adr/0033-chunking-recipe-and-context-header.md) target **256 / 32** (with `min_tokens = 24` and the heading path on unchanged), now that the §5.7 budget-conformance fix has landed: measured over 512 real tokens on the WP-2.10 `mldr-pt` sample, the structure chunker's truncation share is 0.00 % at 256/32 and 0.01–0.05 % at 384/48 (was 3.12 % / 27.18 %), so 384/48 is viable but is not the target until its quality is re-measured post-fix. The values stay provisional, and the recipe becomes the engine's default only when ADR-0033 is accepted and the profile leaves the `SEEKY_CHUNK_PROFILE` override for the engine config snapshot (owner WP-2.10); the dense half of the evidence is WP-2.6 Stage B, and the encoding-detection gap that makes the `sdc-smoke` rows incomparable stays with WP-3.4/WP-3.7; §7 Q6's parameter list follows (§4.5 is the normative one). No requirement ID or requirement text changed. |
| 0.4 | 2026-11-29 | Records the 1.0 language decision of [SPEC-0009](SPEC-0009-ocr-asset-pack.md) §7.1 A-5 (decision log D-0042): §5.6 states that an OCR'd document keeps the language recorded at extraction — `Unknown` when extraction could not identify it — with **no** second identification pass over OCR text in 1.0, that the OCR path runs no identifier of its own (SPEC-0009-R15), and that a re-identification pass is deferred to a later revision needing no index migration. §6.1 records where the rule is verified. No requirement ID or requirement text changed. |
| 0.3 | 2026-11-29 | **Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029).** Merge records and the reviewer's non-blocking corrections: decision-log references renumbered to D-0014 (SPEC-0006 §4.5), D-0015 (golden baselines), and D-0016 (model-independent chunking) after main took D-0012/D-0013, with the acceptance recorded in the shared D-0017; §7's Q2/Q3/Q4 rows are marked Resolved with the recorded decisions; `extract.max_failed_records` added to §4.5; R4's `mbox_partial_is_refused_above_max_failed_records` added to §6.1; R21 says only that the chunker reports `ChunkStats` counts (the estimate is per chunk on `Chunk.token_estimate`). |
| 0.3 | 2026-11-29 | Third-pass revision (PR #44 second review): Q13 is closed by the SPEC-0002 v1.2 §5.5 golden-baseline amendment (D-0015), so no blocking question remains; `ChunkStats::truncated_passages` is removed and R21 leaves model-max truncation to `seeky-infer`'s telemetry plus the WP-3.4 report (D-0016); `Block.language` is added so R15's per-block claim is assertable, with the document language persisted and block language extraction-time metadata; R4 bounds the MBOX partial by `max_failed_records`; §5.3 records deletions instead of claiming none; §5.7's overlap caveat is explicit (an overlap may move the next start, never an end); R24's ADR-0021 rule is a cross-spec constraint on SPEC-0009; Q1's `indexing.md` §2.4 correction landed on the branch; the review-response table covers both passes. Still **Draft**. |
| 0.2 | 2026-11-29 | Revision after the first delegated review (PR #44): R15/R16 no longer require per-passage analyzer routing and instead record language metadata under the single-analyzer-per-generation constraint (SPEC-0006 §4.3, ADR-0030); R23/R24 keep only the OCR candidate threshold, the per-page `OcrProvenance`, and the re-OCR comparison, with writing and scheduling deferred to SPEC-0009/WP-3.8 and `seeky-infer` removed from the crates; R4 allows the MBOX record-level partial it already described; R5's preservation property is restated with NFC and the hyphen join recorded as deletions; R19 states the boundary-anchoring rule and the end-merge exception; Q13 makes the golden-snapshot migration a decision-log entry plus a versioned SPEC-0002 §5.5/SPEC-0006-R23 amendment rather than a smoke-gate flag; §6.2 R3 moves to `sdc-m`; the PDF goldens are marked `hw-tests`; the fuzz budget gets a provisional number; `ChunkStats` and the missing counters are added; crate placement is explicit; the OCR provenance is per page; `Timeout`/`MemoryLimit` permanence and the per-language routing deferral are recorded (Q14, Q15). Still **Draft**. |
| 0.1 | 2026-11-29 | Initial draft (Lane P10): structured blocks, locators and offsets for all supported formats (Appendix B); normalization with offset mapping; the OCR provenance and scanned-path contract; file classes and the ADR-0024 opt-in (Appendix A); language identification and analyzer wiring; the model-independent, structure-aware chunker with a stable key and heading-path embedding input; isolation, limits, fuzz targets; typed errors and privacy; R1–R24. Status: **Draft**. |

## Appendix A — File classes (normative)

`Document` files are indexed by default; `Code` files only when
`index.code_indexing` is on (ADR-0024). The extension list is the single
authoritative list; adding an entry is a spec change.

| Class | Extensions | Format |
|---|---|---|
| Document | `txt` `text` `log` | `PlainText` |
| Document | `md` `markdown` `rst` | `Markdown` / `Rst` |
| Document | `html` `htm` | `Html` |
| Document | `pdf` | `Pdf` |
| Document | `docx` | `Docx` |
| Document | `xlsx` | `Xlsx` |
| Document | `xls` | `Xls` |
| Document | `pptx` | `Pptx` |
| Document | `odt` | `Odt` |
| Document | `ods` | `Ods` |
| Document | `odp` | `Odp` |
| Document | `rtf` | `Rtf` |
| Document | `epub` | `Epub` |
| Document | `eml` | `Eml` |
| Document | `mbox` | `Mbox` |
| Document | `csv` | `Csv` |
| Document | `json` `jsonl` | `Json` / `Jsonl` |
| Document | `xml` | `Xml` |
| Document | `yaml` `yml` | `Yaml` |
| Document | `toml` | `Toml` |
| Document | `adoc` `asciidoc` `typ` `tex` `latex` `ltx` `bib` `texi` `texinfo` `org` `textile` `wiki` `mediawiki` `creole` `pod` `rdoc` `t2t` `fountain` `nfo` `srt` `vtt` `sbv` `ass` `ssa` `tsv` `ics` `vcf` | `PlainText` |
| Document | `mkd` `mkdn` `mdown` `mdwn` `mkdown` `markdn` `mdtxt` `mdtext` `mdx` `rmd` `qmd` `livemd` | `Markdown` |
| Document | `rest` | `Rst` |
| Document | `xhtml` `xhtm` `xht` `shtml` `shtm` `mhtml` `mhtm` | `Html` |
| Document | `rss` `atom` `opml` `xlf` `xliff` `dita` `ditamap` `dbk` `fb2` | `Xml` |
| Document | `geojson` `json5` `jsonc` `jsonld` | `Json` |
| Document | `ndjson` | `Jsonl` |
| Code | `c` `h` `cpp` `hpp` `cc` `cxx` `hh` `hxx` `cs` `java` `kt` `go` `rs` `py` `pyw` `js` `jsx` `mjs` `cjs` `ts` `tsx` `rb` `php` `pl` `lua` `r` `jl` `swift` `scala` `dart` `sh` `bash` `zsh` `fish` `ksh` `awk` `ps1` `psm1` `psd1` `bat` `cmd` `vbs` `sql` `f` `for` `f77` `f90` `f95` `f03` `f08` `f18` `asm` `s` `m` `mm` `cu` `cuh` `zig` `groovy` `proto` `v` `sv` `glsl` `hlsl` `wgsl` `ex` `exs` `nim` `cr` `cmake` `mk` `tf` `hcl` `nix` `graphql` `gql` `tcl` `hs` `ada` `adb` `ads` `vhdl` `elm` `pas` `dpr` `erl` `hrl` `clj` `cljs` `cljc` `lisp` `scm` `el` | `CodeText` |
| Image | `png` `jpg` `jpeg` `webp` `tif` `tiff` `bmp` | `Image` |

Notes:

- The `Code` row is ADR-0024's list, verbatim.
- v0.6 (maintainer decision, D-0140) adds the light-markup, subtitle,
  calendar/contact, and text-data variants above. Each routes to an existing
  line-based text extractor, so the binary test, the size cap, and the
  `Malformed` rules of §5 apply unchanged; markup is indexed as text until a
  format gets its own extractor. The list is extensive on purpose: there is no
  user-defined extension list.
- Deliberately absent: executables, libraries, archives, audio,
  video, databases, and unsupported image formats (`avif`, `heic`, `heif`, `gif`, `ico`); `env` and other secret-carrying config
  files; `ini`/`cfg`/`conf`/`properties` (application settings, not
  documents); `ipynb` and `svg` (embedded base64 or drawing data would flood
  the lexical index; they need their own extractors).
- `doc` (legacy binary Word) is **not** supported in v1: `calamine` covers
  spreadsheets only, and no permissive binary-Word parser is selected yet
  (§7 Q5). A `.doc` file is therefore outside this table: never enqueued, never
  misparsed.
- `ods` and `odp` were added in v0.21 via the hand-written ODF subset parser
  (`formats/odf.rs` over `zip_support` + `xml`, no new dependency).
- A file with an extension outside this table is never enqueued (SPEC-0007-R40);
  deleting the entry is how a type is retired. `vhd` was retired in v0.18
  (ADR-0079) because it collides with Windows Virtual Hard Disk images; `vhdl`
  remains supported.

## Appendix B — Per-format blocks and locators (normative)

| Format | Block kinds produced | Locator | Partial policy | Notes |
|---|---|---|---|---|
| `PlainText`, `Log`, `Rst` | `Paragraph`, `Heading{level}`, `ListItem`, `Code` | `Line` | atomic | text only; binary test first |
| `Csv` | `TableCell` | `Line` | atomic | text only; binary test first |
| `Markdown` | `Heading{level}`, `Paragraph`, `ListItem`, `Code`, `TableCell` | `Line` | atomic | ATX + setext |
| `Html` | `Title`, `Heading{level}`, `Paragraph`, `ListItem`, `TableCell`, `Code` | `Line` of the extracted text | atomic | script/style/noscript/comments removed; RFC 2557 MHTML/MHTM MIME envelopes unwrapped (non-HTML subresources skipped before transfer decoding; `Subject` fallback title) |
| `Pdf` | `Paragraph`, `Heading` (only when tagged), `TableCell` (best effort), `Boilerplate` | `Page` | **page-level partial** ≤ `max_failed_page_ratio` | pages with little text are OCR candidates |
| `Docx` | `Heading{level}`, `Paragraph`, `ListItem`, `TableCell`, `Code` | `Line` | atomic | body order; headers/footers `Boilerplate` |
| `Odt` | as `Docx` | `Line` | atomic | `content.xml`, body order |
| `Rtf` | `Heading{level}`, `Paragraph`, `ListItem`, `TableCell` | `Line` | atomic | documented control-word subset |
| `Xlsx`, `Xls` | `SheetRow`, `TableCell` (header row), `Heading{level:1}` (sheet name) | `SheetCell { sheet, row, col }` | atomic | cached values only; hidden sheets indexed |
| `Ods` | `SheetRow`, `TableCell` (header row), `Heading{level:1}` (sheet name) | `SheetCell { sheet, row, col }` | atomic | `content.xml`, display text with typed-value fallback; bounded repeat counters (filler repeats never materialized); cached values only |
| `Pptx` | `SlideTitle`, `SlideBody`, `Caption` (notes), `ListItem`, `TableCell` | `Slide` | atomic | hidden slides indexed |
| `Odp` | `SlideTitle`, `SlideBody`, `Caption` (notes), `ListItem`, `TableCell` | `Slide` | atomic | `content.xml`, `draw:page` slides in content order (handout pages skipped); notes mapped by `draw:page-thumbnail` page number with ordinal fallback; textless deck is `Empty` |
| `Epub` | as `Html`, per spine item | `Line` | atomic | nav/NCX excluded; heading stack per spine item |
| `Eml` | `MessageHeader`, then body blocks as `Html`/`PlainText` | `Line` | atomic | attachments never opened |
| `Mbox` | per message: `MessageHeader`, then body blocks | `Line` | per message: a malformed record is counted, the file continues | `From ` record split |
| `Image` | OCR passages only (page 1; a TIFF can have more, SPEC-0009-R39) | `Page` | atomic | only when `index.image_ocr` is on (ADR-0078, R33); fast lane skips below `min_bytes`/`min_side_px` as `Empty`, hands eligible images to OCR as `ImageOnly` |
| `CodeText` | `Heading{level}` (declarations), `Paragraph` (comments/docstrings), `Code` (bodies) | `Line` | atomic | only when `index.code_indexing` is on; 5 lexical families (`.m` uses first-line Objective-C vs MATLAB/Octave heuristic); semantic lane distills comments + declarations (ADR-0075, R31) |
| `Json`, `Jsonl`, `Xml`, `Yaml`, `Toml` | `Code`, `Paragraph` | `Line` | atomic | text view; no schema interpretation |

`Boilerplate` may appear in any paginated format. `Table` blocks are emitted as
their cells (`TableCell`), never as one joined row blob, so a snippet can point at
the cell. An extractor that cannot determine a heading level emits
`Heading{level: 1}` rather than `Paragraph`, so the heading path stays useful.
