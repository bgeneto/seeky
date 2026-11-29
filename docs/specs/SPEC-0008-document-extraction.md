# SPEC-0008 — Document extraction, language ID, and chunking

| Field | Value |
|---|---|
| Status | Draft |
| Version | 0.1 |
| Owner | Maintainer |
| Phase / work packages | Phase 3 — WP-3.4, WP-3.5, WP-3.9 |
| Crates touched | `seeky-extract` (extractors, normalization, language ID, chunker, OCR adapter), `seeky-core` (block, locator, chunk and error types), `seeky-engine` (file classes, the code-indexing setting, pipeline integration), `seeky-infer` (OCR transcription only through the SPEC-0005 trait) |
| Governing docs | [vision](../product/vision.md) P3, P5, P6, P8; [ADR-0018](../adr/0018-lexical-first-availability.md); [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0021](../adr/0021-no-generative-models-in-product.md); [ADR-0022](../adr/0022-permissive-license-gate.md); [ADR-0024](../adr/0024-source-code-indexing-opt-in.md); [architecture/overview](../architecture/overview.md) §1 (subsystem 2); [architecture/indexing](../architecture/indexing.md) §2.3, §2.4, §4; [methodology](../benchmarks/methodology.md) §2.5, §3.1 |
| Benchmark gates | I1, I3, R3 (no regression with the new extractors); extraction text fidelity (report); fuzz-clean (CPU-hours); OCR gates only via SPEC-0009 |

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
OCR provenance that lets a better OCR engine re-transcribe only the files it
affects; and the isolation, limits, fuzz budget and typed errors that make an
untrusted-input parser safe to ship.

**Done means:** for every supported format, a fixture yields the same block
kinds, locators and offsets on every platform; a result can open at the page,
slide, sheet cell or line it came from; a rename or move changes no embedding
input (I5 stays truthful); a malformed, encrypted, oversized or hostile file
produces a typed reason and never a panic or a partial index entry; and the
chunker's parameters are the ones the WP-2.10 bake-off selected, recorded in a
versioned chunking key.

## 2. Scope

- **In:** format detection and routing; structured extraction for TXT/MD/HTML/
  PDF/DOCX/XLSX/XLS/PPTX/ODT/RTF/EPUB/EML/MBOX plus the data and markup formats
  classified as documents (Appendix A); normalization and offset mapping;
  boilerplate marking; scanned-page detection and the OCR *contract* (provenance,
  selection, precedence); language identification and its wiring to analyzers;
  the chunker and the embedding-input recipe; the versioned chunking key; file
  classes and the ADR-0024 source-code opt-in; deadlines, memory caps, panic
  isolation, the extraction seam, fuzz targets; typed errors and privacy.
- **Out and owned elsewhere:** the OCR engines, their bake-off, the OCR asset
  pack, OCR budgets O1–O4, and OCR scheduling (SPEC-0009; this spec only carries
  the provenance and selection contract); storage rows, the `passages` table and
  `file_contents` (SPEC-0006, whose §4.2 comment delegates the `locator` and
  `heading_path` payloads to this spec); job scheduling, lanes, cache, reconcile
  (SPEC-0007); model sessions, tokenizers and parity (SPEC-0005); analyzer
  bake-off outcomes (WP-2.7); ranking down-weighting of boilerplate (WP-4.5);
  UI (SPEC-0014 v2).

## 3. Requirements (EARS)

Requirements are grouped by work package. The chunking requirements are
implemented in WP-3.4; their *parameters* are owned by the WP-2.10 bake-off and
their acceptance is a config change, never a spec edit.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| | **Structured extraction (WP-3.4)** | | |
| SPEC-0008-R1 | When an extractor reads a supported document, it shall return an ordered list of blocks, each carrying a kind, its text span in the extracted text, and a locator where the format has one, such that the spans are non-overlapping, strictly increasing, and inside the extracted text, and every non-whitespace character of the extracted text belongs to at most one block. | golden `blocks_have_ordered_disjoint_spans`; property `block_spans_are_monotonic_and_in_bounds` | Open |
| SPEC-0008-R2 | The extractor set shall produce blocks, locators and block kinds exactly as Appendix B specifies for TXT, MD, HTML, PDF, DOCX, XLSX/XLS, PPTX, ODT, RTF, EPUB, EML, MBOX, and the document-class data and markup formats of Appendix A. | golden `format_goldens` (one fixture per format, Appendix B assertions); property `every_supported_format_has_an_extractor` (Appendix A × registry) | Open |
| SPEC-0008-R3 | The engine shall determine a file's format from its extension and, when the container is ambiguous or contradicts the extension, from its content; a mislabeled file shall be extracted with the detected format or refused with a typed `Unsupported`/`Malformed` error, and shall never be handed to the wrong parser. | unit `mislabeled_container_is_detected_or_refused_with_typed_error`; unit `pdf_renamed_to_docx_is_not_parsed_as_docx` | Open |
| SPEC-0008-R4 | If a document is malformed, encrypted, or truncated, then the extractor shall return either a typed error or, only for a paginated PDF, a partial result that lists the failed pages and keeps the readable ones; an archive-container format (DOCX, XLSX, PPTX, ODT, EPUB) shall fail atomically rather than yield a partial document, and no case shall panic. | unit `malformed_pdf_keeps_readable_pages_and_lists_failed_ones`; unit `broken_zip_container_is_a_hard_typed_error`; unit `encrypted_pdf_is_encrypted_not_empty`; fuzz corpus `malformed_*` | Open |
| SPEC-0008-R5 | The normalizer shall apply Unicode NFC, collapse whitespace per the documented rules, rejoin words hyphenated across a PDF line break, and mark repeated page headers and footers as boilerplate, while exposing a raw-to-normalized offset mapping so that every block span and locator still points at the original position; it shall never drop text silently. | unit `normalization_preserves_the_raw_to_normalized_offset_map`; unit `pdf_line_break_hyphenation_is_rejoined_with_valid_offsets`; unit `repeated_page_header_is_marked_not_dropped`; property `normalized_text_keeps_every_non_whitespace_character` | Open |
| SPEC-0008-R6 | The engine shall classify every supported file as a document or as source code using Appendix A as the single authoritative list; while the source-code setting is off (the default) it shall not extract, chunk, embed, or index a source file at all; turning the setting on shall enqueue the existing source files at background priority, and turning it off shall remove their entries. | integration `code_files_are_not_indexed_when_the_setting_is_off` (counting extractor: zero calls); integration `enabling_code_indexing_enqueues_background_jobs`; integration `disabling_code_indexing_removes_the_entries`; inspection: Appendix A is the only list | Open |
| SPEC-0008-R7 | The extractor shall enforce a per-format input-size cap before reading past it, shall detect binary content before decoding it, and shall return `TooLarge` or `Binary` respectively; a text file with a small amount of invalid UTF-8 may be decoded lossily with the replacement count recorded, but a file that fails the binary test shall never become text. | unit `oversized_file_is_skipped_before_reading_past_the_cap`; unit `binary_content_is_rejected_not_lossily_decoded`; unit `mostly_text_with_few_bad_bytes_is_decoded_and_counted` | Open |
| SPEC-0008-R8 | When a document yields no extractable text (empty file, image-only PDF, presentation of images), the engine shall record its file row and filename entry with a typed reason (`Empty` or `ImageOnly`) so the file stays findable by name and the reason is visible in health, rather than dropping it silently. | integration `image_only_pdf_keeps_its_filename_entry_with_a_typed_reason`; unit `empty_file_is_recorded_once` | Open |
| SPEC-0008-R9 | Extraction shall report per-file statistics — format, bytes read, characters extracted, block count, failed page count, duration — and shall expose no document text, file name, or path in any error, event, span, or statistic. | unit `extraction_stats_are_counts_and_sizes_only`; unit `extraction_errors_contain_no_sentinels` | Open |
| | **Hardening (WP-3.5)** | | |
| SPEC-0008-R10 | Every extraction shall run under a wall-clock deadline, a memory cap, and panic isolation; when a limit is exceeded or a panic occurs, the engine shall return the typed `Timeout`, `MemoryLimit`, or `PanicContained` error, keep the previous version of the document, and continue with the next job. | unit with fake clock `extractor_deadline_yields_timeout_and_keeps_the_previous_version`; unit `extractor_panic_is_contained_and_typed`; unit with fake allocator gauge `extractor_memory_cap_stops_extraction` | Open |
| SPEC-0008-R11 | Extraction shall sit behind a transport-agnostic seam so that the in-process implementation and a same-binary worker-process implementation are interchangeable, and the extraction conformance suite shall pass against both a real in-process extractor and a fake worker transport. | unit `extractor_conformance_passes_for_in_process_and_fake_worker`; inspection: no `seeky-engine` type names the transport | Open |
| SPEC-0008-R12 | The repository shall carry one `cargo-fuzz` target per format family, a committed seed corpus with malformed and truncated variants, a time-boxed CI run, and a recorded CPU-hour budget; a crash, abort, or untyped panic found by fuzzing shall block the release until fixed. | inspection `fuzz_targets_cover_every_format_family`; CI job report with the CPU-hour budget; corpus inspection | Open |
| SPEC-0008-R13 | Extraction shall be side-effect free with respect to the index: it returns a value and writes nothing, so a failed or cancelled extraction never leaves a partially indexed document. | unit `failed_extraction_leaves_no_partial_document`; inspection: no store handle in `seeky-extract` | Open |
| | **Language identification and analyzers (WP-3.9)** | | |
| SPEC-0008-R14 | The engine shall identify the language of a document and of each sufficiently long block with a native identifier (no neural runtime), returning a primary language tag with a confidence and `Unknown` below a documented threshold, deterministically, and shall never use the file name or path as evidence. | unit `language_id_detects_portuguese_and_english`; unit `short_block_is_unknown_not_guessed`; property `language_id_is_deterministic_and_path_independent` | Open |
| SPEC-0008-R15 | The engine shall record the document language and each passage's language, and shall select each passage's lexical analyzer from that language, falling back to the language-agnostic default analyzer when the language is unknown or unsupported. | unit `file_and_block_languages_are_recorded`; unit `analyzer_follows_passage_language`; unit `unknown_language_uses_the_default_analyzer` | Open |
| SPEC-0008-R16 | When the analyzer configuration for a language changes, the engine shall create a new text generation whose lexical build key differs while every vector is reused from the embedding cache, so an analyzer change never re-embeds a passage. | integration `analyzer_change_rebuilds_lexical_only` (counting `TextEmbedder`: zero passages); unit `analyzer_config_is_part_of_the_lexical_build_key` | Open |
| | **Chunking (WP-3.4; parameters owned by WP-2.10)** | | |
| SPEC-0008-R17 | The chunker shall split a document into chunks that respect hard structure boundaries (page, slide, sheet section, code block, message), prefer paragraph and sentence boundaries, never cross a hard boundary unless a single block exceeds the token budget, never emit an empty chunk, and cover the text without gaps other than the configured overlap. | unit `chunk_never_crosses_a_page_or_slide_boundary`; unit `chunk_prefers_sentence_boundaries`; property `chunks_cover_the_text_without_gaps_beyond_overlap`; property `no_empty_chunks` | Open |
| SPEC-0008-R18 | Each chunk shall carry the in-document heading path of its position, and the embedding input shall be the heading path (when present) followed by the chunk text in the versioned format; the file name, folder path, extension, and any out-of-document metadata shall never appear in the embedding input. | unit `embedding_input_is_heading_path_then_text`; property `rename_and_move_never_change_the_embedding_input`; unit `document_without_headings_has_an_empty_heading_path` | Open |
| SPEC-0008-R19 | Chunk boundaries shall be locally determined, so that an edit changing a bounded region re-chunks only the neighbourhood of the edit: every chunk more than one chunk away from the edited span shall keep its text hash, and appending to a document shall preserve every earlier chunk. | property `local_edit_changes_only_nearby_chunks` (random edits; hashes outside a one-chunk window unchanged); property `appending_preserves_earlier_chunks` | Open |
| SPEC-0008-R20 | The chunking key shall be derived from the chunk recipe alone and shall not include the embedding model, its revision, or its tokenizer revision, so a model swap re-embeds without re-chunking; the recipe shall include the estimator version, target, overlap and minimum size, the heading-path format version, the normalization version, and the per-file chunk cap. | unit `model_swap_does_not_change_the_chunking_key`; unit `chunking_key_changes_with_every_recipe_element`; unit `new_chunking_never_mutates_old_passages` | Open |
| SPEC-0008-R21 | The chunker shall budget with a documented, versioned token estimator, and the active model's tokenizer shall validate at generation build time; a passage above the model's maximum shall be truncated only by the manifest rule, with the truncation counted and reported, and the truncated-passage fraction on the corpus shall stay under the threshold set by the WP-3.4 report. | unit `estimator_is_conservative_for_portuguese_and_english`; unit `over_budget_passage_is_truncated_and_counted`; report gate (truncation fraction) | Open |
| SPEC-0008-R22 | The chunker shall merge blocks below the minimum size into a neighbouring chunk of the same section instead of emitting a fragment, shall cap a document at the configured maximum number of chunks with a deterministic and counted truncation, and shall be deterministic for a fixed document and recipe. | unit `tiny_blocks_merge_into_neighbouring_chunks`; unit `oversized_document_is_capped_with_a_counted_reason`; property `chunking_is_deterministic` | Open |
| | **OCR contract and the scanned path (WP-3.4; pack and engines are SPEC-0009's)** | | |
| SPEC-0008-R23 | The engine shall mark a page or document whose extractable text is below the configured threshold as an OCR candidate; when the OCR pack is installed it shall add the transcribed text as passages with source `ocr` and provenance — engine identifier, engine revision, preprocessing version, page/region locator, mean confidence when provided — and a change of engine or revision shall re-OCR only the files whose recorded provenance differs. | unit `scanned_page_is_marked_when_text_is_below_the_threshold`; unit `ocr_passages_carry_engine_revision_and_locator`; integration `ocr_engine_change_requeues_only_files_with_old_provenance` | Open |
| SPEC-0008-R24 | Where the OCR pack is absent, a scanned page shall produce no passages and the typed `ImageOnly` reason, which the pipeline records as a permanent skip — never a failure, never a retry, and never generated text; OCR work shall run after text extraction in the scheduling priority of SPEC-0007's semantic lane, so text documents are never delayed behind OCR; nothing but the verbatim transcription shall ever be added to the index. | integration `scanned_page_without_the_pack_is_not_an_error_and_produces_no_text`; integration `ocr_jobs_run_below_text_semantic_priority`; inspection `no_generated_text_besides_ocr_transcription` (ADR-0021) | Open |

Status: `Open` → `Implemented` (code and its test merged; the WP is named, for
example `Implemented (WP-3.4)`) → `Verified` (benchmark gate passed; report
linked). The commit that implements or verifies a requirement updates its row;
the header status and the [specs index](README.md#index) follow (README rule 6).

## 4. Interfaces

Signatures are normative in shape. New public types live in `seeky-core` unless
stated; `seeky-core` keeps its dependency limit (`serde` + `thiserror`,
SPEC-0001-R14), so parsing libraries stay in `seeky-extract`.

### 4.1 Extracted document

```rust
pub struct DocText {
    /// The text the store persists (SPEC-0006 `file_contents.text`) and into
    /// which every block span and chunk span points, in Unicode scalar values.
    pub text: String,
    /// Raw→normalized runs, used inside extraction to keep locators truthful.
    /// Not persisted.
    pub offset_map: Vec<OffsetRun>,
}
pub struct OffsetRun { pub raw_start: u32, pub raw_end: u32, pub norm_start: u32, pub norm_end: u32 }

pub struct TextSpan { pub start: u32, pub end: u32 }   // chars into DocText.text

pub enum BlockKind {
    Title, Heading { level: u8 }, Paragraph, ListItem, TableCell, Code,
    SlideTitle, SlideBody, SheetRow, MessageHeader, Caption,
    Boilerplate, Other,
}
pub struct Block {
    pub kind: BlockKind,
    pub span: TextSpan,
    pub locator: Option<Locator>,     // seeky-core::storage::Locator (Page | Slide | SheetCell | Line | Region)
}

pub enum DocumentFormat {
    PlainText, Markdown, Html, Pdf, Docx, Xlsx, Xls, Pptx, Odt, Rtf, Epub,
    Eml, Mbox, Csv, Json, Jsonl, Xml, Yaml, Toml, Rst, Log, CodeText,
}
pub enum FileClass { Document, Code }        // persisted in SPEC-0006 `files.file_class`

pub struct OcrProvenance {
    pub engine_id: String, pub engine_revision: String,
    pub preprocessing_version: u32,
    pub pages: Vec<u32>, pub mean_confidence: Option<f32>,
} // persisted per file by SPEC-0009's schema addition (WP-3.8); this spec owns
  // its content and the comparison rule that decides a re-OCR
pub struct PartialInfo { pub failed_pages: Vec<u32>, pub failed_messages: u32 }

pub struct ExtractedDocument {
    pub format: DocumentFormat,
    pub text: DocText,
    pub blocks: Vec<Block>,
    pub language: Option<LanguageGuess>,
    pub partial: PartialInfo,
    pub ocr: Option<OcrProvenance>,
    pub stats: ExtractionStats,
}
pub struct ExtractionStats {
    pub bytes_read: u64, pub chars: u32, pub blocks: u32,
    pub pages: u32, pub failed_pages: u32,
    pub lossy_replacements: u32, pub duration_us: u64,
}
```

`DocText.text` is authoritative: `passages.start_offset/end_offset`
(SPEC-0006 §4.2) index it in **characters**, not bytes, and `Block.span` and
`Chunk.span` use the same unit. `offset_map` exists only so that normalization
cannot make a locator lie; it is dropped before the store sees the document.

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
    pub max_chars: u32,
    pub max_memory_bytes: u64,
    pub max_failed_page_ratio: f32,    // PDF partial tolerance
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
pub struct InProcessExtraction { /* registry, limits, gauge, &dyn OcrTranscriber */ }
pub struct WorkerExtraction { /* same trait, separate process; §7 Q2 */ }

// The OCR engine arrives as `seeky_core::OcrTranscriber` (SPEC-0005): this crate
// never depends on `seeky-infer` (SPEC-0001 §4.4), and OCR engines are SPEC-0009's.

pub enum ExtractError {
    Unsupported { format: DocumentFormat },
    Malformed { format: DocumentFormat, stage: ParseStage },
    Encrypted { format: DocumentFormat },
    TooLarge { limit_bytes: u64 },
    TooManyChars { limit_chars: u32 },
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
`MemoryLimit`, `Panic`, `Unsupported`, `Io`.

### 4.3 Language identification

```rust
pub struct LanguageGuess { pub tag: String, pub confidence: f32, pub unknown: bool } // tag is a BCP-47 primary subtag
pub trait LanguageIdentifier: Send + Sync { fn identify(&self, text: &str) -> LanguageGuess; }
```

`tag` is a primary language subtag (`pt`, `en`, `es`, …); a script is not a
language. The identifier is a native library (no ONNX session) and its
implementation is chosen at WP-3.9 (§7 Q7).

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

pub fn chunk(doc: &ExtractedDocument, recipe: &ChunkRecipe, cancel: &CancelToken) -> Vec<Chunk>;
pub fn embedding_input(chunk: &Chunk, input_recipe_version: u16) -> std::borrow::Cow<'_, str>;
```

The **chunking key** is `blake3(canonical ChunkRecipe JSON)` and is computed in
`seeky-store` (SPEC-0006 §4.3: keys live there); `seeky-extract` returns the
canonical recipe, the store writes the `chunkings` row. `HeadingRef::text` is
in-document text and is part of the embedding input; it is persisted only inside
`passages.heading_path` (SPEC-0006 §4.2) and never appears in logs.

### 4.5 Configuration keys

Defaults are provisional; the owner column names the report that may change one.

| Key | Default | Owner |
|---|---|---|
| `extract.deadline_ms` | 20000 | WP-3.5 |
| `extract.memory_cap_bytes` | 536870912 (512 MiB) | WP-3.5 |
| `extract.max_chars_per_file` | 8000000 | WP-3.4 |
| `extract.max_bytes.pdf` | 268435456 (256 MiB) | WP-3.4 |
| `extract.max_bytes.office` / `.ebook` / `.mail` | 134217728 / 134217728 / 268435456 | WP-3.4 |
| `extract.max_bytes.text` | 33554432 | WP-3.4 |
| `extract.max_failed_page_ratio` | 0.2 (above → `Malformed`, not partial) | WP-3.4 |
| `extract.binary.nul_ratio_percent` | 2 | WP-3.4 |
| `extract.language.min_chars` | 40 | WP-3.9 |
| `extract.language.confidence_floor` | 0.5 | WP-3.9 |
| `extract.chunk.target_tokens` | 384 | WP-2.10 bake-off |
| `extract.chunk.overlap_tokens` | 48 | WP-2.10 |
| `extract.chunk.min_tokens` | 24 | WP-2.10 |
| `extract.chunk.max_chunks_per_file` | 2000 | WP-3.4 |
| `extract.ocr.text_threshold_chars_per_page` | 40 | SPEC-0009 (WP-3.8) |
| `index.code_indexing` | `false` (ADR-0024) | WP-3.4 + WP-7.6 |

## 5. Behavior details

### 5.1 Detection and routing

1. Lowercase the extension; look it up in Appendix A.
2. Known signature check: `%PDF-` → PDF; `PK\x03\x04` → a ZIP container, then
   `[Content_Types].xml`/`mimetype` distinguishes DOCX/XLSX/PPTX/ODT/EPUB;
   `{\rtf` → RTF; `From ` at a record start with `\nFrom ` records → MBOX;
   `\xD0\xCF\x11\xE0` (OLE2) → legacy XLS.
3. If the extension and the signature disagree, the signature wins when it
   identifies a supported container; otherwise the file is `Malformed` for the
   extension's parser and is not handed to another parser (R3).
4. An extension that is not in Appendix A is never enqueued (SPEC-0007 only
   schedules supported files); a file inside a watched root that changes to an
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
- **XLSX/XLS.** One block per non-empty row (`SheetRow`), locator
  `SheetCell { sheet, row, col: 0 }`; the sheet name is a `Heading { level: 1 }`
  at the top of the sheet and therefore the first element of the heading path;
  cached values are indexed, formulas' source text is not; hidden sheets are
  indexed and marked in the heading path (§7 Q11).
- **PPTX.** Per slide: title, body, notes (`Caption`); locator `Slide`. Hidden
  slides are indexed and marked (§7 Q11).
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

The normalizer never deletes text (R5); every transformation is recorded in
`offset_map`, which is asserted by a property test.

### 5.4 Scanned path and OCR provenance

- A page (PDF) or document (image-only container) whose extractable text is
  below `extract.ocr.text_threshold_chars_per_page` is marked
  `ocr_candidate`; the mark is derived, not stored as a new column.
- With the OCR pack absent: no text, reason `ImageOnly`, file row and filename
  entry kept (R8, R24).
- With the pack present: OCR runs in the semantic lane below text work; the
  transcribed text becomes passages with `source = 'ocr'`, the page/region
  locator, and `OcrProvenance`. Provenance is stored per file by SPEC-0009's
  schema addition (WP-3.8) and compared per file: equal
  engine/revision/preprocessing → no re-OCR; different → the file is re-queued
  and its OCR passages replaced.
- OCR text is verbatim transcription; no caption, summary, or description is
  ever produced (ADR-0021, R24). Engines, packs, and budgets are SPEC-0009's.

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
- The guess is metadata. It selects the analyzer (R15) and labels evaluation
  slices (SPEC-0004); it never changes chunking, embedding input, or ranking
  weights.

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
   chunk of the same section (or backward at end of document), unless that would
   cross a hard boundary; a short page is still indexed.
6. **Cap.** After `max_chunks_per_file`, the rest of the document is dropped with
   a counted `ChunkCap` reason (never silently).
7. **Estimation.** `EstimatorId { name: "chars-per-token", version: 1 }`: a
   script-aware upper bound (Latin ≈ 3.2 chars/token, CJK ≈ 1.6, mixed = the
   weighted maximum), chosen to over-estimate so that truncation is rare. The
   active model's tokenizer is *not* used to place boundaries (R20); it validates
   at build time and a passage over the model maximum is truncated by the
   manifest rule and counted (R21).
8. **Determinism and stability.** No randomness, no reliance on absolute
   offsets or document length, stable ordering. Because step 2 only looks
   forward from the chunk's own start, an edit can only move the chunk that
   contains it and the next one (R19).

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

- **Deadline.** Checked between pages, blocks, and files; exceeding it returns
  `Timeout { stage }`. The budget covers one file, not one job.
- **Memory.** The extractor counts what it allocates through a gauge; the cap is
  per extraction. An allocation that would cross the cap returns
  `MemoryLimit`, and the process is not trusted to reclaim it silently. OS-level
  enforcement (rlimit/job object) is only required if a worker transport is
  adopted (§7 Q2).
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
| encrypted PDF or archive | `Encrypted` | `skipped: Encrypted` |
| over the size cap | `TooLarge` | `skipped: TooLarge` |
| over the character cap | `TooManyChars` | `skipped: TooLarge` |
| binary content | `Binary` | `skipped: Binary` |
| no text | `Empty` | `skipped: Empty`, file row + filename entry kept |
| image-only, no pack | `ImageOnly` | `skipped: ImageOnly`, file row + filename entry kept |
| deadline | `Timeout` | `skipped: Timeout` |
| memory cap | `MemoryLimit` | `skipped: MemoryLimit` |
| panic | `PanicContained` | `skipped: Panic` |
| worker death | `WorkerExited` | `failed: Busy` then backoff (Q2) |
| I/O | `Io` | transient (SPEC-0007 R10) |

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
| `format_goldens` (per Appendix B), `every_supported_format_has_an_extractor` | golden / property | R2 |
| `mislabeled_container_is_detected_or_refused_with_typed_error`, `pdf_renamed_to_docx_is_not_parsed_as_docx` | unit | R3 |
| `malformed_pdf_keeps_readable_pages_and_lists_failed_ones`, `broken_zip_container_is_a_hard_typed_error`, `encrypted_pdf_is_encrypted_not_empty`, fuzz corpus | unit / fuzz | R4 |
| `normalization_preserves_the_raw_to_normalized_offset_map`, `pdf_line_break_hyphenation_is_rejoined_with_valid_offsets`, `repeated_page_header_is_marked_not_dropped`, `normalized_text_keeps_every_non_whitespace_character` | unit / property | R5 |
| `code_files_are_not_indexed_when_the_setting_is_off`, `enabling_code_indexing_enqueues_background_jobs`, `disabling_code_indexing_removes_the_entries` + inspection | integration / inspection | R6 |
| `oversized_file_is_skipped_before_reading_past_the_cap`, `binary_content_is_rejected_not_lossily_decoded`, `mostly_text_with_few_bad_bytes_is_decoded_and_counted` | unit | R7 |
| `image_only_pdf_keeps_its_filename_entry_with_a_typed_reason`, `empty_file_is_recorded_once` | integration / unit | R8 |
| `extraction_stats_are_counts_and_sizes_only`, `extraction_errors_contain_no_sentinels` | unit | R9 |
| `extractor_deadline_yields_timeout_and_keeps_the_previous_version`, `extractor_panic_is_contained_and_typed`, `extractor_memory_cap_stops_extraction` | unit (fake clock/gauge) | R10 |
| `extractor_conformance_passes_for_in_process_and_fake_worker` + inspection | unit | R11 |
| `fuzz_targets_cover_every_format_family` + CI report + corpus | inspection / CI | R12 |
| `failed_extraction_leaves_no_partial_document` + inspection | unit | R13 |
| `language_id_detects_portuguese_and_english`, `short_block_is_unknown_not_guessed`, `language_id_is_deterministic_and_path_independent` | unit / property | R14 |
| `file_and_block_languages_are_recorded`, `analyzer_follows_passage_language`, `unknown_language_uses_the_default_analyzer` | unit | R15 |
| `analyzer_change_rebuilds_lexical_only`, `analyzer_config_is_part_of_the_lexical_build_key` | integration / unit | R16 |
| `chunk_never_crosses_a_page_or_slide_boundary`, `chunk_prefers_sentence_boundaries`, `chunks_cover_the_text_without_gaps_beyond_overlap`, `no_empty_chunks` | unit / property | R17 |
| `embedding_input_is_heading_path_then_text`, `rename_and_move_never_change_the_embedding_input`, `document_without_headings_has_an_empty_heading_path` | unit / property | R18 |
| `local_edit_changes_only_nearby_chunks`, `appending_preserves_earlier_chunks` | property | R19 |
| `model_swap_does_not_change_the_chunking_key`, `chunking_key_changes_with_every_recipe_element`, `new_chunking_never_mutates_old_passages` | unit | R20 |
| `estimator_is_conservative_for_portuguese_and_english`, `over_budget_passage_is_truncated_and_counted`; truncation-fraction report | unit / report | R21 |
| `tiny_blocks_merge_into_neighbouring_chunks`, `oversized_document_is_capped_with_a_counted_reason`, `chunking_is_deterministic` | unit / property | R22 |
| `scanned_page_is_marked_when_text_is_below_the_threshold`, `ocr_passages_carry_engine_revision_and_locator`, `ocr_engine_change_requeues_only_files_with_old_provenance` | unit / integration | R23 |
| `scanned_page_without_the_pack_is_not_an_error_and_produces_no_text`, `ocr_jobs_run_below_text_semantic_priority`, inspection `no_generated_text_besides_ocr_transcription` | integration / inspection | R24 |

Golden extraction fixtures store the expected block list (kind, span, locator),
not a text snapshot only, so a structure regression fails the same way a text
regression does. Property tests use `proptest` with fixed seeds (AGENTS.md §6
Tests). No test asserts ranking quality; ranking is `seeky-bench`'s.

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| Extraction fidelity (normalized edit similarity per format) | SDC rendered slice, `dev` | T1 CPU-only | ≥ the as-built measured value per format; the exact floor is fixed by the WP-3.4 report and may only rise | WP-3.4 report |
| I1 (changed file lexically searchable, ≤ 1 MB text) | `sdc-s` watcher workload, new extractors | T1 CPU-only | ≤ 2 s p95 after debounce | B0 |
| I3 (initial semantic index of `sdc-s`) | `sdc-s` | T1 CPU-only | ≤ 30 min (stretch ≤ 10) | B2 |
| R3 (peak RSS with a 200-page PDF and an XLSX corpus) | `sdc-s` | T1 CPU-only | ≤ 1.5 GB | B2 |
| Fuzz-clean | per-format corpus | CI, time-boxed | 0 crashes, aborts, or untyped panics in the agreed CPU-hours | WP-3.5 report |
| Truncation fraction (report) | `sdc-s` | T1 CPU-only | ≤ the threshold fixed by WP-2.10 + WP-3.4; a change above it is a chunking-key change | WP-3.4 report |
| O1–O4 | scanned slice | — | defined and owned by SPEC-0009, never here | SPEC-0009 |

The fidelity gate is a **report-owned threshold**: this spec sets the rule (never
below the as-built value, never weaker after the change) and the WP-3.4 report
sets the number. A threshold change is a config change with a report, not a spec
edit; a change to *what* fidelity means (the metric) is a spec change.

### 6.3 Inspection

- Appendix A is the only file-class and extension list in the workspace; the
  as-built `supported_ext` list is removed, not duplicated (R6).
- `seeky-extract` does not depend on `seeky-infer` or `seeky-store` (SPEC-0001
  §4.4); OCR arrives as a `seeky_core::OcrTranscriber`.
- No model ID, tensor name, dimension, or tokenizer revision appears in the
  extractor or chunker (P8); the token budget comes from `ChunkRecipe`.
- No generative model, caption, summary, or description path exists (ADR-0021).
- No `unsafe` outside an audited module; no `unwrap`/`expect` on parsed input,
  file I/O, or user data.
- Every extractor is reachable through `Extractor`/`ExtractionService`, and the
  registry covers Appendix A exactly (a test builds the registry and compares).
- No extension list, parser, or chunking constant in `seeky-engine` or
  `seeky-store`.

## 7. Risks and open questions

Blocking questions first; a spec cannot be accepted while one is open.

| # | Question or risk | Recommendation / proposed default | Owner, when | Blocking? |
|---|---|---|---|---|
| Q1 | **Chunking key vs the embedding tokenizer.** `indexing.md` §2.4 budgets chunks "using the active embedding model's tokenizer", but ADR-0018 requires chunking before any model exists (lexical-first), and SPEC-0006 §7 Q7 shows that a tokenizer-dependent key forces a full re-chunk plus lexical rebuild when the first model arrives. | **Model-independent chunking** (R20): a versioned script-aware estimator places boundaries; the model's tokenizer validates at build time and an over-budget passage is truncated by the manifest rule with a counted event (R21). This refines `indexing.md` §2.4 and resolves SPEC-0006 Q7; the doc gets a corrective sentence at acceptance. A tokenizer-dependent key remains possible later as a new chunker version with its own generation. | Acceptance reviewer; implemented WP-3.4 | **Yes** |
| Q2 | **In-process vs worker-process extraction.** Plan §13 defers this to "WP-3.5 fuzz evidence + ADR". A worker contains a native-library crash that `catch_unwind` cannot, at the cost of IPC, startup, memory, and a second process to supervise; `indexing.md` §2.3 permits a same-binary worker under a dedicated ADR, while ADR-0008 forbids a sidecar *service*. | Ship **in-process** for WP-3.4/WP-3.5 behind the `ExtractionService` seam (R11), with deadline, memory cap, panic containment and per-format fuzzing; adopt a same-binary worker only if the WP-3.5 fuzz evidence shows an uncontainable crash, decided by ADR. | WP-3.5 report + ADR | **Yes** |
| Q3 | **Partial-extraction policy and its interaction with the index.** A partial PDF can index unreadable or half-scanned documents; an atomic policy can lose a 400-page report to one broken page. SPEC-0006 §4.2 delegates the `locator`/`heading_path` payloads to this spec. | Page-level partial **only** for PDF, only below `max_failed_page_ratio` (0.2), with the failed pages recorded in health; archive containers fail atomically (R4). Locator JSON keys are Appendix B's; `heading_path` is the JSON array of `{level, text}`. | Acceptance reviewer; implemented WP-3.4 | **Yes** |
| Q4 | **Block and locator taxonomy ownership.** New types in `seeky-core` must not drift from SPEC-0006's storage comment, and a `Message` locator (for MBOX) would be an additive variant. | Types in `seeky-core`, taxonomy in Appendix B, additive changes are spec changes. v1 uses `Line` for non-paginated formats including EML/MBOX, so no `Locator` variant is added now; a `Message { index }` variant is a later, additive change with a SPEC-0006 §4.2 comment update (see R-d). | Acceptance reviewer; SPEC-0006 owner for the comment | **Yes** (ownership) |
| Q5 | **Parser and crate choices for the new formats (ODT, RTF, EPUB, EML, MBOX) and for structured DOCX/PPTX/XLSX.** The as-built code uses regexes over XML and `zip`/`calamine`/`pdfium-render`. Structured parsing needs either hand-written subset parsers or new crates; every new dependency must pass ADR-0022 and is added through the root `Cargo.toml` owner, not by a worker. | Prefer the existing permissive crates (`zip`, `calamine`, `pdfium-render`) plus hand-written OOXML/ODF/RTF subset parsers for structure, and one permissive MIME parser for EML/MBOX if its license is confirmed; no GPL/AGPL/NC parser (mupdf etc.). The WP-3.4 brief lists the approved additions before work starts. | WP-3.4 brief / orchestrator (ADR-0022) | No |
| Q6 | **Chunking parameters** (target 384, overlap 48, min 24) and their interaction with NPU static buckets. | Provisional; the WP-2.10 bake-off owns the grid and the values; the estimator's conservatism keeps static-bucket truncation rare, which audit A11 requires to become visible and counted rather than silent. | WP-2.10 | No |
| Q7 | **Language-identifier library.** Candidates differ in accuracy on short text, size, and license; a wrong language changes the analyzer, not the content. | A native, permissive library; choose at WP-3.9 with a small accuracy check on the SDC pt/en slices and a size review; `Unknown` whenever confidence is low (R14). | WP-3.9 | No |
| Q8 | **EML/MBOX semantics:** which headers, body preference, attachments. | `Subject`/`From`/`To`/`Date` as one `MessageHeader` block; `text/plain` preferred, `text/html` converted; attachments never opened and counted as skipped. | WP-3.4 | No |
| Q9 | **EPUB order and navigation.** Spine order is reading order; the nav/NCX duplicates it. | Index the spine in order; exclude the nav document and NCX as navigation; headings extend the heading path per spine item. | WP-3.4 | No |
| Q10 | **Boilerplate: mark or drop?** Dropping text breaks offsets and can remove real content; keeping it pollutes passages. | Mark only (R5); ranking down-weights boilerplate passages (WP-4.5) and the chunker may treat a boilerplate block as a soft boundary. | WP-3.4 / WP-4.5 | No |
| Q11 | **Hidden sheets/slides and notes.** They are real content but invisible to a casual reader; indexing them can surprise. | Index hidden sheets and slides (marked in the heading path) and speaker notes; they are content the user created. Report the choice in the WP-3.4 report. | WP-3.4 | No |
| Q12 | **RTF scope.** RTF is a large format with embedded objects; a full implementation is out of proportion. | Documented control-word subset (paragraphs, runs, `\outlinelevel` headings, tables, `\uN`, code pages); embedded objects and images ignored and counted. | WP-3.4 | No |
| R-a | The as-built regex extractors lose reading order and runs; replacing them changes every passage boundary, so the SPEC-0002 §5.5 golden snapshot and the WP-1.8 `sdc-smoke` gate will move. | Re-capture the golden snapshot in the WP-3.4 commit that changes chunking, and re-baseline the smoke gate through the ADR-gated `--allow-config-change` path (SPEC-0003 R31, decision log D-0006); the plan §15.3 row names both. | WP-3.4 / orchestrator | No |
| R-b | SDC fixtures may not exercise tables, hidden slides, or multi-column PDFs, making the fidelity gate weak. | The WP-3.4 report lists the fixtures it used per format and adds synthetic ones for tables, lists, hidden sheets and two-column PDFs (SPEC-0004 corpus changes belong to WP-1.3's owner). | WP-3.4 / WP-1.3 | No |
| R-c | PDF reading order for multi-column layouts is the library's, not the logical order; a heuristic can make it worse. | Report reading-order accuracy per format in the fidelity report; no heuristic in v1. A better extractor is a bake-off decision with a report. | WP-3.4 | No |
| R-d | A `Message` locator and a richer block taxonomy are likely to be wanted after MBOX lands. | Additive `seeky-core` variants plus a SPEC-0006 §4.2 comment update; no migration (the column is TEXT JSON). | Maintainer, after WP-3.4 | No |
| R-e | OCR lives behind an optional pack, so CI cannot exercise the real transcriber; a fake `OcrTranscriber` proves the contract, not the quality. | Contract tests use a fake; quality gates run in SPEC-0009's bake-off on hardware; the provenance test uses the fake's identity. | WP-3.5 / WP-3.8 | No |

### Document conflicts noted while drafting

Per AGENTS.md §2 these are reported, not silently resolved:

1. **Chunking tokenizer (Q1).** `indexing.md` §2.4 says "token-budgeted using the
   active embedding model's tokenizer"; ADR-0018 and SPEC-0006 Q7 require
   chunking before a model exists. This spec refines the architecture sentence in
   Q1; the architecture doc should carry the correction at acceptance.
2. **Source-code default.** The as-built `supported_ext` in
   `crates/seeky-extract/src/extract.rs` accepts source files and therefore
   indexes them by default, contradicting ADR-0024 decision 2 (audit A12).
   Appendix A is authoritative and the as-built list is replaced in WP-3.4; A12
   closes there.
3. **ADR-0024's "authoritative list lives in SPEC-0008".** Appendix A reproduces
   ADR-0024's code list verbatim and classifies the data/markup formats as
   documents; it additionally treats `rst` and `log` as documents, which
   ADR-0024 does not name but its principle ("markup and data formats are
   documents") covers. Flagged for the reviewer; no ADR change requested.
4. **Locator/heading-path payloads.** SPEC-0006 §4.2 fixes the columns and their
   JSON *shape* in a comment and delegates the content to this spec; Appendix B
   defines the keys (`page`, `slide`, `sheet`/`row`/`col`, `line`, `region`) and
   `heading_path` as `[{level, text}]`. No SPEC-0006 requirement changes.
5. **Golden snapshot and smoke gate (R-a).** SPEC-0002 §5.5 and SPEC-0006 R23
   require the committed golden snapshot to stay unchanged; a spec-authorized
   chunking/extraction change necessarily changes it. The resolution is an
   explicit re-capture with the ADR-0017/SPEC-0003 re-baseline path, recorded in
   the WP-3.4 commit — not a silent snapshot update.
6. **Extraction fidelity has no lettered budget.** The methodology defines the
   *metric* (normalized edit similarity, §3.1) but no gate ID; this spec makes it
   a report-owned threshold (§6.2) and does not invent a locked budget.

## 8. Changelog

| Version | Date | Change |
|---|---|---|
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
| Document | `rtf` | `Rtf` |
| Document | `epub` | `Epub` |
| Document | `eml` | `Eml` |
| Document | `mbox` | `Mbox` |
| Document | `csv` | `Csv` |
| Document | `json` `jsonl` | `Json` / `Jsonl` |
| Document | `xml` | `Xml` |
| Document | `yaml` `yml` | `Yaml` |
| Document | `toml` | `Toml` |
| Code | `c` `h` `cpp` `hpp` `cc` `cxx` `cs` `java` `kt` `go` `rs` `py` `pyw` `js` `jsx` `mjs` `cjs` `ts` `tsx` `rb` `php` `pl` `lua` `r` `jl` `swift` `scala` `dart` `sh` `bash` `zsh` `ps1` `psm1` `bat` `cmd` `vbs` `sql` `f` `for` `f77` `f90` `f95` `f03` `asm` | `CodeText` |

Notes:

- The `Code` row is ADR-0024's list, verbatim.
- `doc` (legacy binary Word) is **not** supported in v1: `calamine` covers
  spreadsheets only, and no permissive binary-Word parser is selected yet
  (§7 Q5). A `.doc` file is therefore outside this table: never enqueued, never
  misparsed.
- `ods` and `odp` are out of v1 scope for the same reason (structure-aware ODF
  parsers are not selected yet). Adding them is an additive spec change.
- A file with an extension outside this table is never enqueued (SPEC-0007);
  deleting the entry is how a type is retired.

## Appendix B — Per-format blocks and locators (normative)

| Format | Block kinds produced | Locator | Partial policy | Notes |
|---|---|---|---|---|
| `PlainText`, `Log`, `Rst` | `Paragraph`, `Heading{level}`, `ListItem`, `Code` | `Line` | atomic | text only; binary test first |
| `Csv` | `TableCell` | `Line` | atomic | text only; binary test first |
| `Markdown` | `Heading{level}`, `Paragraph`, `ListItem`, `Code`, `TableCell` | `Line` | atomic | ATX + setext |
| `Html` | `Title`, `Heading{level}`, `Paragraph`, `ListItem`, `TableCell`, `Code` | `Line` of the extracted text | atomic | script/style/noscript/comments removed |
| `Pdf` | `Paragraph`, `Heading` (only when tagged), `TableCell` (best effort), `Boilerplate` | `Page` | **page-level partial** ≤ `max_failed_page_ratio` | pages with little text are OCR candidates |
| `Docx` | `Heading{level}`, `Paragraph`, `ListItem`, `TableCell`, `Code` | `Line` | atomic | body order; headers/footers `Boilerplate` |
| `Odt` | as `Docx` | `Line` | atomic | `content.xml`, body order |
| `Rtf` | `Heading{level}`, `Paragraph`, `ListItem`, `TableCell` | `Line` | atomic | documented control-word subset |
| `Xlsx`, `Xls` | `SheetRow`, `TableCell` (header row), `Heading{level:1}` (sheet name) | `SheetCell { sheet, row, col }` | atomic | cached values only; hidden sheets marked |
| `Pptx` | `SlideTitle`, `SlideBody`, `Caption` (notes), `ListItem`, `TableCell` | `Slide` | atomic | hidden slides marked |
| `Epub` | as `Html`, per spine item | `Line` | atomic | nav/NCX excluded; heading stack per spine item |
| `Eml` | `MessageHeader`, then body blocks as `Html`/`PlainText` | `Line` | atomic | attachments never opened |
| `Mbox` | per message: `MessageHeader`, then body blocks | `Line` | per message: a malformed record is counted, the file continues | `From ` record split |
| `CodeText` | `Code`, `Paragraph` (comments) | `Line` | atomic | only when `index.code_indexing` is on |
| `Json`, `Jsonl`, `Xml`, `Yaml`, `Toml` | `Code`, `Paragraph` | `Line` | atomic | text view; no schema interpretation |

`Boilerplate` may appear in any paginated format. `Table` blocks are emitted as
their cells (`TableCell`), never as one joined row blob, so a snippet can point at
the cell. An extractor that cannot determine a heading level emits
`Heading{level: 1}` rather than `Paragraph`, so the heading path stays useful.
