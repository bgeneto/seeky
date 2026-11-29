# SPEC-0009 — OCR asset pack: CPU default tier, optional GPU pack

| Field | Value |
|---|---|
| Status | Draft |
| Version | 0.1 |
| Owner | Maintainer |
| Phase / work packages | Phase 2, 3 — WP-2.11 (screening handoff), WP-3.8 (bake-off, engine, pack) |
| Crates touched | `seeky-core` (OCR types and the `OcrEngine` slot, config), `seeky-infer` (ORT engine and the OS-native adapter), `seeky-extract` (candidate-page rasterization through PDFium, image decoding, the `OcrTranscriber` hand-off), `seeky-store` (the additive OCR provenance tables), `seeky-engine` (OCR lane, scheduling, outcome recording). **Not** `seeky-provision`: download, verification, install, and rollback are [SPEC-0013](SPEC-0013-provisioning-and-distribution.md)'s. |
| Governing docs | [vision](../product/vision.md) P1, P2, P3, P4, P5, P6, P7, P8; [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0021](../adr/0021-no-generative-models-in-product.md); [ADR-0022](../adr/0022-permissive-license-gate.md); [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md); [architecture/indexing](../architecture/indexing.md) §2.3; [architecture/inference-and-models](../architecture/inference-and-models.md) §1–§4; [SPEC-0005](SPEC-0005-model-manifest-and-ort-adapter.md) §4.2; [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) §4; [SPEC-0008](SPEC-0008-document-extraction.md) R23/R24 and §5.4 |
| Benchmark gates | O1–O4 ([methodology](../benchmarks/methodology.md) §5.4), S2 and S5 while OCR runs (§5.1), I1/I3 no regression (§5.2), the §8.6 new-engine margin for the GPU pack, and §8.8 determinism |

## 1. Problem and goal

A scanned PDF has no text layer, so extraction returns nothing, the file is
findable only by name, and the words on the page are invisible to search. Seeky
answers this with OCR: an **optional asset pack** that transcribes the visible
text of candidate pages and writes it into the index as ordinary passages, so a
scanned report, contract, or book is searchable like any other document.

WP-2.11 screened the candidate field and named finalists per tier without
choosing a winner: on the CPU tier PP-OCRv6 tiny, PP-OCRv6 medium, and
`Windows.Media.Ocr` are a statistical tie on the 2026-11-29 Stage A set
(CER 0.70 %, 0.57 %, 0.65 %; every one clean on the four blank pages and
deterministic), while the GPU tier's three finalists were **not measured** on
that host. Florence-2 was screened out: its `<OCR>` task stops at the token
bound (CER 43.8 %) and the base size emits text on **all four** blank pages.
WP-3.8 owns the remaining measurement, the default selection, and its ADR.

This spec is therefore the **contract around the choice**, not the choice:
which asset classes exist, what an OCR engine must be and must never do, when a
page is a candidate, how per-page provenance makes a re-OCR cheap, how the pack
fails when it is absent, how OCR stays inside the CPU-first budgets and behind
the governor, and how nothing about a page — pixels or text — ever leaves the
machine. It is the missing half of [SPEC-0008](SPEC-0008-document-extraction.md)
R23/R24, which define the candidate threshold, the `OcrProvenance` value, and
the `ImageOnly` outcome, and defer the engine, the pack, the writing, and the
scheduling to here.

**Done means:** on a machine with the CPU OCR pack, a scanned PDF becomes
searchable within the O1–O4 budgets at background priority, its hits open at the
right page, and a later engine upgrade re-transcribes only the pages that
actually changed; on a machine without the pack, the same file is still
findable by name, reports `ImageOnly` once, and is never retried, never fails
extraction, and never receives generated text.

## 2. Scope

- **In:** the two asset classes (CPU default tier, optional GPU pack) and their
  identity, licence metadata, and separation; the `OcrEngine` contract and its
  two implementation shapes (detection + recognition, and the gated
  transcription decoder); the OS-native component's availability rule; page
  candidate selection and the `ImageOnly`/`TextOnly`-family outcomes; PDF page
  rasterization and image decoding with typed failures and limits; language
  coverage for pt/en and the unsupported-language behaviour; the per-page
  provenance record and the re-OCR rule; OCR lane scheduling, concurrency,
  cancellation, session unloading, and search preemption; O1–O4 measurement
  obligations; typed events and privacy; the additive storage tables.
- **Out and owned elsewhere:** which model is the CPU default, whether OCR is on
  by default, and whether a GPU pack ships at all (WP-3.8's bake-off and ADR,
  §7 Q1–Q3); the model manifest schema, ORT sessions, parity-on-load, and the
  greedy decode loop (SPEC-0005 — extended, not redefined, by §4.1); download,
  signature, resume, install, repair, and capability state (SPEC-0013);
  extraction, normalization, chunking, language identification, and the
  provenance *value* (SPEC-0008); job queue, lanes, cache, reconcile, memory
  ceiling, and governor modes (SPEC-0007); stores, index generations, and
  channels (SPEC-0006); ranking, including boilerplate down-weighting (Phase 4);
  UI, strings, and the pack's Settings screen (SPEC-0014 v2); the visual pack
  (SPEC-0016) — an OCR'd page and a visual unit are complementary
  representations of the same file (ADR-0023).
- **Not in scope at all:** any generative use. OCR here is verbatim
  transcription of visible text; no caption, summary, description, or
  answer (ADR-0021).

## 3. Requirements (EARS)

Requirements are grouped by work package. WP-2.11 rows define the pack's shape
and the evidence that gates it; WP-3.8 rows define behaviour. Every threshold
marked *provisional* is owned by the WP-3.8 report and was not measured in
WP-2.11 Stage A.

| ID | WP | Requirement | Verification | Status |
|---|---|---|---|---|
| SPEC-0009-R1 | 2.11 | The engine shall expose exactly two OCR asset classes — the **CPU default tier**, which alone can provide OCR capability, and the **optional GPU pack**, which is an independent install — and shall define no third class; no model, graph, runtime, or OS component may be reachable as OCR unless it is declared in one of the two, and the OS-native component, which ships no files, shall be declared in the CPU default tier with an OS identity and zero downloadable bytes rather than as a separate class. | inspection of the asset resolver and the manifest `class` values; unit `ocr_asset_class_is_cpu_or_gpu_only`; unit `os_component_is_declared_in_the_cpu_tier_with_zero_files` | Open |
| SPEC-0009-R2 | 2.11 | While the CPU default tier is active, the engine shall load exactly one selected model family and the graphs that family needs (a detector plus recognizer, or one transcription model), all named by the WP-3.8 ADR and the model manifest, and shall never load a second family, a challenger, or a fallback of a different family at runtime. | inspection of the OCR loader (one family per tier); unit `cpu_tier_loads_one_family_only` | Open |
| SPEC-0009-R3 | 2.11 | Where a GPU pack is installed, the engine shall use it only for OCR, shall never make it a dependency of the default path, shall never download or activate it without an explicit user action, and its absence or removal shall change no text-path result, no index generation, and no CPU-tier behaviour. | integration with a fake pack `gpu_pack_absence_changes_nothing`; unit `gpu_pack_is_never_selected_for_text_workloads` (fake providers); inspection: no GPU provider reaches the query or embedding path | Open |
| SPEC-0009-R4 | 2.11 | Before a GPU pack may ship, its bake-off report shall clear the [methodology](../benchmarks/methodology.md) §8.6 OCR margin over the CPU default tier on the reference GPU and pass O4a/O4b on the scanned-document slices, and every provider variant of the pack that the engine may load on CPU fallback shall transcribe the parity page set identically to the pack's reference variant (SPEC-0005-R17 parity, ADR-0025 item 1); until all hold, the GPU pack shall not be published, offered, or installed. | benchmark gate (GPU margin, pending a GPU host); parity test `gpu_pack_variants_transcribe_parity_pages_identically` (`hw-tests`); report review | Open |
| SPEC-0009-R5 | 2.11 | This spec shall select no default: the CPU default model, the default on/off state of OCR, and the existence of a GPU pack are decided by WP-3.8's bake-off report and its ADR, and the engine shall read all three from configuration and the manifest rather than from a compiled-in constant. | inspection: no model id, size, or language list is hardcoded in `seeky-infer`/`seeky-engine` OCR code (audit A10 rule); unit `ocr_selection_comes_from_config_and_manifest` | Open |
| SPEC-0009-R6 | 2.11 | An OCR asset shall be installable only when its manifest entry carries the SPDX licence, the ADR-0022 status, a licence file, a notice file, and an upstream URL, and the provisioner shall refuse an OCR asset whose licence is not ADR-0022-allowed; an excluded candidate (OCRia, OXR-1.0, `gety-ocr-v0`, dots.ocr) shall be impossible to install, not merely absent from the shortlist. | unit `ineligible_ocr_asset_is_refused` (provisioner gate, fake manifest); inspection of the candidates and licensing records | Open |
| SPEC-0009-R7 | 3.8 | `OcrEngine` shall be the only entry point through which the engine obtains transcribed text, every implementation — detection + recognition on ONNX Runtime, the gated transcription decoder, and the OS-native component — shall satisfy it, and the OS-native adapter shall add no ONNX Runtime session and no second inference engine to the default path. | compile-time `Send + Sync` and trait-object assertions; inspection `cargo tree`/`deny.toml` (ORT direct in `seeky-infer`, OS binding behind `cfg(windows)`); unit `os_adapter_implements_ocr_engine_without_ort` | Open |
| SPEC-0009-R8 | 3.8 | `OcrEngine::recognize_page_detailed` shall return the page text, its lines, and the mean confidence when the engine provides scores (`None` otherwise), shall accept no prompt, temperature, or sampling parameter, and `recognize_page` shall delegate to it so a single implementation cannot diverge. | unit `ocr_engine_detailed_api_is_prompt_free`; unit `recognize_page_delegates_to_detailed`; inspection of the trait signature | Open |
| SPEC-0009-R9 | 3.8 | For the same page pixels, engine, and preprocessing version, two transcriptions shall produce identical text and identical line order, on every platform and run, including the transcription decoder's greedy decode loop. | `hw-tests` `ocr_transcription_is_byte_identical_across_runs`; determinism row of the WP-3.8 report (§8.8) | Open |
| SPEC-0009-R10 | 3.8 | OCR output shall enter the index only as the verbatim transcribed text of a page, with no added caption, summary, description, translation, or annotation, and no generative model shall be consulted anywhere in the OCR path. | inspection (ADR-0021: no generative role in the manifest or traits, no prompt parameter); unit `ocr_passages_are_page_text_verbatim` | Open |
| SPEC-0009-R11 | 3.8 | When a page's extractable text is below `extract.ocr.text_threshold_chars_per_page`, the engine shall treat it as an OCR candidate; while a page's extractable text is at or above that threshold, the engine shall never transcribe it, even with the pack installed, so a page never carries both a text-layer passage and an OCR duplicate of itself. | unit `page_above_threshold_is_never_ocrd`; integration `text_layer_page_gets_no_ocr_passages` | Open |
| SPEC-0009-R12 | 3.8 | The engine shall own the key `extract.ocr.text_threshold_chars_per_page` (provisional default 40 characters per page) and its benchmark owner, and changing it shall not create a generation, re-embed any passage, or rewrite any stored text, because the candidate mark is derived at extraction time; it may only make files re-OCR candidates on their next pass. | unit `threshold_change_creates_no_generation_and_no_reembedding`; unit `threshold_change_marks_candidates_on_the_next_pass` | Open |
| SPEC-0009-R13 | 3.8 | Every OCR attempt shall resolve to a typed per-page outcome — `TextLayer`, `Transcribed { chars }`, `NoText`, `UnsupportedLanguage { language }`, `ImageOnly`, or `Failed { reason }` — and a typed per-file outcome — `TextOnly`, `Ocred { pages }`, `PartialOcred { pages, pages_skipped }`, `ImageOnly`, `Unavailable { reason }`, or `Failed { reason }` — with no free-text or catch-all variant, and a page with no recognised text shall never be recorded as a failure. | unit `page_and_file_outcomes_are_typed_and_exhaustive`; unit `blank_page_is_no_text_not_a_failure` | Open |
| SPEC-0009-R14 | 3.8 | Where the OCR pack is absent, unavailable, or disabled, a candidate page shall produce no passages, its page outcome shall be `ImageOnly`, and the file shall record `ImageOnly` when the pack is absent or disabled — the SPEC-0008-R24 permanent skip — or `Unavailable { reason }` when the state is recoverable (provisioning, a missing OS language pack, an unsupported platform); in every case the file's row and filename entry shall be kept, no job shall be reported as an error, no page shall receive generated text, and no retry loop shall run. | integration `scanned_page_without_the_pack_is_image_only_and_not_retried`; unit `image_only_is_a_permanent_skip_and_unavailable_is_not` | Open |
| SPEC-0009-R15 | 3.8 | When a document's identified language is not in the active engine's declared language set, the engine shall record `UnsupportedLanguage` for its candidate pages, produce no passages from them, count them in health, and stop retrying until the engine or the document changes; when the language is unknown, the engine shall attempt the page, and the resulting OCR text — not the page image — feeds the SPEC-0008 language identifier, so a page is never guessed independently of its document. | unit `unsupported_language_is_skipped_not_transcribed`; unit `unknown_language_page_is_attempted_and_labelled_from_its_text`; inspection: pt and en are required of any selected CPU default (§7 Q1) | Open |
| SPEC-0009-R16 | 3.8 | The engine shall rasterize only candidate pages of a PDF, on demand, one page per render call through the PDFium path that `seeky-extract` already owns, using the configured DPI (provisional 300) and the manifest's declared preprocessing recipe, and shall never render the pages that are not candidates, nor hold more page images in memory than `ocr.concurrency` allows. | integration `only_candidate_pages_are_rendered` (counting renderer); unit `non_candidate_pages_never_rasterised`; unit `page_images_in_flight_never_exceed_concurrency` | Open |
| SPEC-0009-R17 | 3.8 | An image file shall be treated as a single-page document whose page number is 1, and decoding shall accept PNG, JPEG, and WebP within the configured pixel and byte caps, returning the typed `UnsupportedImage`, `ImageTooLarge`, or `DecodeFailed` failures and never panicking on malformed input. | unit `image_file_is_page_one`; unit `oversized_image_is_refused_by_pixel_cap`; unit `unsupported_image_format_is_typed`; fuzz target `ocr_image_decode_never_panics` | Open |
| SPEC-0009-R18 | 3.8 | Rasterization and decoding shall run under the extraction deadline and memory cap of SPEC-0008-R10 and share the extraction panic isolation; an exceeded limit shall end that file's OCR as a permanent typed `Failed { reason }` with the previous file version kept, never as a partial document and never as a retry loop. | unit with fake clock `ocr_deadline_is_permanent_and_keeps_the_previous_version`; unit with fake allocator gauge `ocr_memory_cap_stops_the_page` | Open |
| SPEC-0009-R19 | 3.8 | Per file the engine shall persist the provenance SPEC-0008-R23 defines — engine id, engine revision, preprocessing version, and a per-page record with page number and mean confidence when provided — and shall additionally persist, per page, the raster's SHA-256 and the transcribed text's SHA-256, so a changed page is identifiable; a stored record that is missing, malformed, or of an unknown shape shall be treated as absent (a re-OCR candidate) and shall never panic or abort a job. | unit `ocr_provenance_records_page_granularity`; unit `malformed_provenance_is_treated_as_absent`; unit `provenance_hash_is_path_independent` | Open |
| SPEC-0009-R20 | 3.8 | A file shall be re-OCR'd when its recorded engine id, engine revision, or preprocessing version differs from the active engine's (SPEC-0008-R23), or when a candidate page's current raster hash differs from the recorded one; the engine shall re-transcribe only the pages that changed, reuse the stored text of unchanged pages, and replace a changed page's prior OCR passages in one transaction with the new ones. | integration `engine_change_reocrs_only_affected_files`; integration `changed_page_is_reocred_alone_and_its_old_passages_replaced`; integration `unchanged_pages_reuse_stored_text_without_engine_calls` (counting fake engine) | Open |
| SPEC-0009-R21 | 3.8 | The OCR tables shall be added by a forward-only, additive migration that creates new tables only, leaves every existing row and every `files` column untouched, keeps the store openable at the previous schema for a rollback binary under the SPEC-0006-R6 rules, and creates no index generation, no channel, and no vector: OCR text lives in the text channel as passages with `source = 'ocr'`. | integration `ocr_migration_is_additive_and_reopenable`; integration `ocr_migration_keeps_existing_passages_unchanged`; inspection `ocr_never_creates_a_generation_or_channel` | Open |
| SPEC-0009-R22 | 3.8 | OCR shall run in the semantic lane below text work with at most `ocr.concurrency` pages in flight (provisional default 1, maximum 2 on the 4-thread CPU budget); while the governor is `paused` no new page shall start, and `full_speed` may raise concurrency to the maximum but shall never change the tier, enable a discrete GPU for the CPU tier, or relax O1/O2. | integration with fake governor `paused_governor_starts_no_ocr_page`; integration `full_speed_raises_concurrency_but_not_the_tier`; unit `ocr_never_exceeds_the_configured_concurrency` | Open |
| SPEC-0009-R23 | 3.8 | While OCR is running, interactive search shall keep S2 (hybrid p95 ≤ 120 ms) and the interference ratio S5 (≤ 1.5); OCR shall hold no lock across a page transcription and shall yield between pages. | benchmark gates S2 and S5 during OCR; concurrency test `query_completes_while_an_ocr_page_is_running` | Open |
| SPEC-0009-R24 | 3.8 | The CPU default tier shall be measured and reported against O1 (≤ 2.0 s/page p95), O2 (≤ 1.0 GB peak RSS added), O3 (≤ 150 MB download), and both O4 criteria (≤ 0.5 % inserted-word rate; ≤ 1 % of no-text images producing text) on T1 CPU-only at background priority, and a miss shall be reported as a miss; the GPU pack's numbers shall be reported separately and never substituted for the CPU tier's. | benchmark gates O1–O4 (report); report review; the GPU-tier numbers stay *pending* until measured on a GPU host | Open |
| SPEC-0009-R25 | 3.8 | When OCR is cancelled — governor pause, shutdown, user reindex, or a stale job — the engine shall stop before the next page and inside the decoder at the manifest's `cancel_check_interval`, commit no OCR passage and no provenance for the cancelled file, and, on resume, re-transcribe only the pages that have no committed text. | integration `cancelled_ocr_leaves_no_partial_file` (fake clock, no sleeps); integration `resume_reocrs_only_uncommitted_pages` | Open |
| SPEC-0009-R26 | 3.8 | The engine shall release OCR sessions after `ocr.session_idle_seconds` (provisional 120) of idleness and on a memory-pressure signal, shall report the cold load of the next job, and while sessions are loaded the process shall stay inside O2. | unit with fake clock and allocator gauge `ocr_sessions_unload_on_idle_and_pressure`; integration `next_ocr_job_reloads_after_unload_and_reports_cold_load` | Open |
| SPEC-0009-R27 | 3.8 | If the OCR engine fails to load, fails parity-on-load, or fails at runtime, then the capability shall move to SPEC-0013-R17's `Failed { reason }`, candidate pages shall resolve to `ImageOnly` with no passages, search and indexing shall continue, the failure shall be reported once through a typed event, and the engine shall not retry the load in a loop. | integration `engine_load_failure_degrades_to_image_only`; integration `runtime_failure_is_reported_once_and_not_retried` | Open |
| SPEC-0009-R28 | 3.8 | OCR progress and health shall be reported through typed events — queued, page done, file skipped with its reason, capability changed — forwarded through the SPEC-0002 §9 event sink, whose payloads carry counts, page numbers, reasons, and durations only. | unit `ocr_events_are_typed`; unit `ocr_event_payloads_carry_no_text_name_or_path` | Open |
| SPEC-0009-R29 | 3.8 | No page pixel, transcribed text, file name, or path shall leave the machine, be written to a log, span, statistic, or event, or be sent to any service; the OS-native component shall be used only through its documented local API, and no OCR path shall open a network connection. | unit `ocr_spans_and_errors_contain_no_page_content` (sentinel fixtures); inspection: no network client in the OCR path; offline run with the network refused | Open |

Status: `Open` → `Implemented` (code and its test merged; the WP is named, for
example `Implemented (WP-3.8)`) → `Verified` (benchmark gate passed; report
linked). The commit that implements or verifies a requirement updates its row;
the header status and the [specs index](README.md#index) follow (README rule 6).

## 4. Interfaces

Signatures are normative in shape; crate placement is normative. Types live in
`seeky-core` (no `ort`, no OS bindings), implementations in the owning crate.

### 4.1 The `OcrEngine` slot, completed

SPEC-0005 §4.2 defines the slot and its `recognize_page -> Result<String>` shape.
The per-page confidence that SPEC-0008-R23 must persist cannot be recovered from
a `String`, so this spec **extends** the trait additively (§7 Q5 records the
choice and the SPEC-0005 amendment it needs):

```rust
// seeky-core::infer — additive to SPEC-0005 §4.2; no existing impl is broken.
pub struct OcrLine { pub text: String, pub confidence: Option<f32> }

pub struct OcrPageText {
    pub text: String,                     // verbatim; NFC applied by the caller's normalizer
    pub lines: Vec<OcrLine>,              // reading order as the engine produced it
    pub mean_confidence: Option<f32>,     // None when the engine scores nothing
}

pub enum OcrTier { CpuDefault, GpuPack }

pub trait OcrEngine: Send + Sync {
    fn descriptor(&self) -> &ActiveModelDescriptor;
    fn tier(&self) -> OcrTier;
    /// BCP-47 primary subtags the deployed graphs can read (for example ["en","pt"]).
    fn supported_languages(&self) -> &[String];

    /// Detailed form. No prompt, temperature, or sampling parameter exists.
    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError>;

    /// SPEC-0005's shape, kept and delegating (R8).
    fn recognize_page(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<String, InferError>;

    /// Release ORT/OS sessions under memory pressure (mirrors VisionEmbedder::unload).
    fn unload(&self);
}
```

`ImageInput` stays SPEC-0005's (`Encoded` or `Rgb8`), so no codec type crosses
the `seeky-core` boundary. A transcription-model engine wraps the existing
`OcrTranscriber` (SPEC-0005-R15) and returns its `OcrTranscription.text` with
`mean_confidence: None`.

### 4.2 Page, file, and failure outcomes

```rust
// seeky-core::ocr
pub enum OcrPageOutcome {
    TextLayer,                                   // text above threshold; OCR not run
    Transcribed { chars: u32 },
    NoText,                                      // engine ran, found no text
    UnsupportedLanguage { language: String },
    ImageOnly,                                   // pack absent/unavailable/disabled (SPEC-0008-R24)
    Failed { reason: OcrFailure },
}

pub enum OcrFileOutcome {
    TextOnly,                                    // no candidate page
    Ocred { pages: u32 },
    PartialOcred { pages: u32, pages_skipped: u32 }, // page cap or per-page failures
    ImageOnly,                                   // no pack; SPEC-0008-R24 permanent skip
    Unavailable { reason: OcrUnavailableReason },
    Failed { reason: OcrFailure },
}

pub enum OcrFailure { Render, Decode, EngineLoad, EngineRuntime, Timeout, MemoryLimit, Cancelled }
pub enum OcrUnavailableReason { PackAbsent, Disabled, LanguagePackMissing, UnsupportedPlatform }

pub struct OcrConfig {
    pub enabled: bool,                          // default false until WP-3.8's ADR (§7 Q2)
    pub tier: OcrTier,
    pub concurrency: u8,                        // 1; max 2 (R22)
    pub page_dpi: u16,                          // 300 (provisional)
    pub preprocessing_version: u32,             // 1; part of provenance and of the re-OCR rule
    pub max_pixels_per_page: u32,               // 16_777_216 (provisional)
    pub max_pages_per_file: u32,                // 500 (provisional; counted, never silent)
    pub session_idle_seconds: u32,              // 120 (provisional)
    pub text_threshold_chars_per_page: u32,     // 40; shared with SPEC-0008 §4.5 (R12)
}
```

`ImageOnly` is a **page** outcome and a **file** outcome. As a page outcome it
means only "no OCR text for this page"; the file outcome decides permanence.
`ImageOnly` at file level is SPEC-0008-R24's permanent skip (pack absent or
disabled) and is never retried. `Unavailable` is distinct: the file may be OCR'd
later without being touched (provisioning finished, OCR was enabled, or a
language pack appeared), so it is neither a permanent skip nor an error.

### 4.3 Storage: two additive tables

The whole addition is two new tables. No `files` column is added (SPEC-0006 owns
that table), and no index, generation, channel, or vector is created.

```sql
-- schema v3, forward-only (SPEC-0006-R6 rules apply)
CREATE TABLE ocr_files (
  file_id               INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
  engine_id             TEXT    NOT NULL,
  engine_revision       TEXT    NOT NULL,
  preprocessing_version INTEGER NOT NULL,
  outcome               TEXT    NOT NULL,       -- OcrFileOutcome, serde JSON, no text
  pages_total           INTEGER NOT NULL,
  pages_ocrd            INTEGER NOT NULL,
  updated_at            INTEGER NOT NULL
);

CREATE TABLE ocr_pages (
  file_id               INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  page                  INTEGER NOT NULL,       -- 1-based; an image file is page 1
  engine_id             TEXT    NOT NULL,
  engine_revision       TEXT    NOT NULL,
  preprocessing_version INTEGER NOT NULL,
  mean_confidence       REAL,                   -- NULL when the engine scores nothing
  raster_sha256         BLOB    NOT NULL,       -- 32 bytes
  text_sha256           BLOB    NOT NULL,       -- 32 bytes, of the normalized text
  chars                 INTEGER NOT NULL,
  updated_at            INTEGER NOT NULL,
  PRIMARY KEY (file_id, page)
) WITHOUT ROWID;
```

`(file_id, page)` is unique, so a re-OCR replaces rather than accumulates. The
tables carry no page pixels and no page text: the text itself is passages.

### 4.4 Typed events

```rust
// seeky-core::ocr
pub enum OcrEvent {
    Progress { files_total: u32, files_done: u32, pages_done: u32, pages_total: u32 },
    FileSkipped { file_id: FileId, outcome: OcrFileOutcome },   // no name, no path
    CapabilityChanged { ready: bool, reason: Option<OcrUnavailableReason> },
}
```

These ride the existing SPEC-0002 §9 event sink. `FileSkipped` carries IDs and
reasons, never a name.

### 4.5 Config keys

| Key | Default | Owner |
|---|---|---|
| `extract.ocr.text_threshold_chars_per_page` | 40 | SPEC-0009 (WP-3.8), R12 |
| `ocr.enabled` | `false` until the ADR | WP-3.8 + maintainer (§7 Q2) |
| `ocr.concurrency` | 1 (max 2) | WP-3.8 report (R22) |
| `ocr.page_dpi` | 300 | WP-3.8 report (R16) |
| `ocr.preprocessing_version` | 1 | this spec (R19) |
| `ocr.max_pixels_per_page` | 16 777 216 | WP-3.8 report (R17) |
| `ocr.max_pages_per_file` | 500 | WP-3.8 report (§7 Q7) |
| `ocr.session_idle_seconds` | 120 | WP-3.8 report (R26) |

## 5. Behavior details

### 5.1 From a file to searchable OCR passages

```text
extract (SPEC-0008) ──► per page: text ≥ threshold? ──yes──► TextLayer, no OCR
                                  │ no
                                  ▼
                    candidate page (derived mark)
                                  │
        pack ready? ──no──► ImageOnly / Unavailable (no text, no error) ─┐
                │ yes                                               │
                ▼                                                   │
      language supported? ──no──► UnsupportedLanguage (skip, counted)│
                │ yes                                               │
                ▼                                                   │
   raster (candidate pages only) ──► OcrEngine ──► text ──► passages │
                │                              (source = 'ocr')     │
                └──► ocr_pages + ocr_files (R19) ────────────────────┘
```

The pipeline writes per file, not per page: either the file's passages and
provenance commit together or neither does (R25, SPEC-0006's single writer).

### 5.2 Candidate selection and the two outcomes

- The candidate mark is **derived**, never stored: SPEC-0008's
  `extract.ocr.text_threshold_chars_per_page` decides it at extraction time, so
  the mark cannot go stale and a threshold change needs no migration (R12).
- `TextOnly` is the file outcome when no page is a candidate. It is also the
  honest answer for a text PDF: the pack must not "improve" a text layer by
  OCRing over it, which would duplicate passages and could only lose accuracy.
- `ImageOnly` means no text will appear for that file under the current pack
  state. It is recorded once, shown in health, and never retried as a job
  (SPEC-0008-R24). Installing the pack, enabling OCR, or an engine change is a
  state change, and the file becomes a candidate again without being
  re-extracted; `Unavailable` is recorded instead of `ImageOnly` whenever the
  blocking state is expected to clear by itself (a download in progress, a
  missing OS language pack), so health never confuses "cannot" with "not yet".

### 5.3 The re-OCR rule

A file needs OCR again when any of these differs from what `ocr_files` /
`ocr_pages` recorded: engine id, engine revision, preprocessing version
(SPEC-0008-R23), or — per page — the current raster hash. The engine then:

1. re-rasterizes and re-transcribes **only** the pages whose raster hash
   changed or whose record is absent;
2. reuses the stored passages of the pages that did not change, without calling
   the engine (R20, proven with a counting fake);
3. replaces the changed pages' OCR passages in one writer transaction, so a
   search never sees two generations of the same page;
4. rewrites the file-level provenance with the active engine's identity.

An engine upgrade therefore costs one pass over the files whose OCR text can
differ, and a re-saved scan costs one page. This is the point of per-page
provenance; a file-level revision alone would force a full re-scan of every
scanned document on every upgrade.

### 5.4 Resource behavior

- **One page at a time by default.** The Stage A per-page times were taken under
  contention and are context only; O1 is a Stage B measurement. The concurrency
  default of 1 exists so that a 4-thread CPU budget is not spent re-optimizing
  a pipeline that is already budget-bound, and the maximum of 2 exists so
  `full_speed` has something to raise.
- **Search preemption is structural.** A page transcription holds no store
  lock; the writer commits per file; the governor's pause is checked between
  pages. S2 and S5 are gates (R23), not aspirations.
- **Memory.** O2 is a ceiling on the peak RSS *added* by OCR. Page images are
  the only additional large allocation, and `ocr.concurrency` bounds them;
  sessions are dropped after idleness and on pressure (R26), which is what keeps
  a 138.6 MB recognizer from being resident forever in a background app.
- **Determinism.** Every selected engine is deterministic by manifest rule
  (SPEC-0005-R15 for transcription models; detection + recognition is
  deterministic by construction). Determinism is reported, not assumed (R9).

### 5.5 Language coverage

Portuguese and English are the product's first languages (P5), so any selected
CPU default must declare both (§7 Q1); a CPU default that cannot read Portuguese
diacritics is not a default. The Stage A evidence is that all three CPU
finalists keep diacritic-insensitive CER within a hundredth of a point of the
diacritic-sensitive number, which is what an accent-carrying Latin dictionary
looks like.

The OS-native component's languages are **installed language packs**, not a
model property: `Windows.Media.Ocr` was screened with `en-US` and `pt-BR`, and a
machine without the document's pack cannot read that page. That is why the
availability rule is per language and why the typed
`OcrUnavailableReason::LanguagePackMissing` exists: it must be a visible,
recoverable state, not a silent empty page (R15, R27).

`MiniCPM-OCR 1.0` declares en/zh only, so if the bake-off were ever to adopt it
it could not be the CPU default and could not serve Portuguese pages — it would
be a GPU-pack candidate with an explicit language limit (R15, §7 Q3).

### 5.6 Failure taxonomy

| Failure | Page outcome | File outcome | Retried? |
|---|---|---|---|
| Pack absent / disabled | `ImageOnly` | `ImageOnly` | No (permanent skip) |
| Provisioning, missing OS language pack, unsupported platform | `ImageOnly` | `Unavailable { reason }` | No, until the state changes |
| Language not supported by the engine | `UnsupportedLanguage` | `PartialOcred` with a skip count | No, until the engine or document changes |
| Render or decode failure | `Failed { Render/Decode }` | `PartialOcred` or `Failed` | No (permanent, §7 Q8) |
| Deadline or memory cap | `Failed { Timeout/MemoryLimit }` | `Failed` | No (SPEC-0008 Q14 rule) |
| Engine load or parity failure | `ImageOnly` | `Unavailable`/`Failed` | No retry loop; a new session may try once |
| Cancellation | `Failed { Cancelled }` (not committed) | none | Yes, on resume, unchanged pages only |

## 6. Acceptance

### 6.1 Tests

Written **before** implementation, hardware-free unless marked `hw-tests`.
Fixtures are synthetic and committed: a two-page scanned PDF built from
public-domain text (ADR-0022), a one-page PNG, a malformed image, a PNG above the
pixel cap, and blank pages. OCR *quality* is a benchmark gate, never a unit test.

| Test | Requirements | Layer |
|---|---|---|
| `ocr_asset_class_is_cpu_or_gpu_only` | R1 | unit |
| `cpu_tier_loads_one_family_only` | R2 | unit |
| `gpu_pack_absence_changes_nothing` | R3 | integration (fake pack) |
| `gpu_pack_is_never_selected_for_text_workloads` | R3 | unit (fake providers) |
| `gpu_pack_variants_transcribe_parity_pages_identically` | R4 | `hw-tests` |
| `ocr_selection_comes_from_config_and_manifest` | R5 | unit |
| `ineligible_ocr_asset_is_refused` | R6 | unit (provisioner gate) |
| `os_adapter_implements_ocr_engine_without_ort` | R7 | unit + inspection |
| `ocr_engine_detailed_api_is_prompt_free` | R8 | compile/inspection |
| `recognize_page_delegates_to_detailed` | R8 | unit |
| `ocr_transcription_is_byte_identical_across_runs` | R9 | `hw-tests` |
| `ocr_passages_are_page_text_verbatim` | R10 | unit |
| `page_above_threshold_is_never_ocrd` | R11 | unit |
| `text_layer_page_gets_no_ocr_passages` | R11 | integration |
| `threshold_change_creates_no_generation_and_no_reembedding` | R12 | integration (counting embedder) |
| `threshold_change_marks_candidates_on_the_next_pass` | R12 | unit |
| `page_and_file_outcomes_are_typed_and_exhaustive` | R13 | unit |
| `blank_page_is_no_text_not_a_failure` | R13 | unit |
| `scanned_page_without_the_pack_is_image_only_and_not_retried` | R14 | integration |
| `image_only_is_a_permanent_skip_and_unavailable_is_not` | R14 | unit |
| `unsupported_language_is_skipped_not_transcribed` | R15 | unit |
| `unknown_language_page_is_attempted_and_labelled_from_its_text` | R15 | unit |
| `only_candidate_pages_are_rendered` | R16 | integration (counting renderer) |
| `non_candidate_pages_never_rasterised` | R16 | unit |
| `page_images_in_flight_never_exceed_concurrency` | R16 | unit |
| `image_file_is_page_one` | R17 | unit |
| `oversized_image_is_refused_by_pixel_cap` | R17 | unit |
| `unsupported_image_format_is_typed` | R17 | unit |
| `ocr_image_decode_never_panics` | R17 | fuzz |
| `ocr_deadline_is_permanent_and_keeps_the_previous_version` | R18 | unit (fake clock) |
| `ocr_memory_cap_stops_the_page` | R18 | unit (fake gauge) |
| `ocr_provenance_records_page_granularity` | R19 | unit |
| `malformed_provenance_is_treated_as_absent` | R19 | unit |
| `provenance_hash_is_path_independent` | R19 | unit |
| `engine_change_reocrs_only_affected_files` | R20 | integration (counting fake engine) |
| `changed_page_is_reocred_alone_and_its_old_passages_replaced` | R20 | integration |
| `unchanged_pages_reuse_stored_text_without_engine_calls` | R20 | integration (counting fake engine) |
| `ocr_migration_is_additive_and_reopenable` | R21 | integration |
| `ocr_migration_keeps_existing_passages_unchanged` | R21 | integration |
| `paused_governor_starts_no_ocr_page` | R22 | integration (fake governor) |
| `full_speed_raises_concurrency_but_not_the_tier` | R22 | integration |
| `ocr_never_exceeds_the_configured_concurrency` | R22 | unit |
| `query_completes_while_an_ocr_page_is_running` | R23 | concurrency (fake engine with a barrier) |
| `ocr_cpu_tier_report_states_o1_to_o4` | R24 | report review (gates, §6.2; not a unit test) |
| `cancelled_ocr_leaves_no_partial_file` | R25 | integration (fake clock, no sleeps) |
| `resume_reocrs_only_uncommitted_pages` | R25 | integration |
| `ocr_sessions_unload_on_idle_and_pressure` | R26 | unit (fake clock + gauge) |
| `next_ocr_job_reloads_after_unload_and_reports_cold_load` | R26 | integration |
| `engine_load_failure_degrades_to_image_only` | R27 | integration |
| `runtime_failure_is_reported_once_and_not_retried` | R27 | integration |
| `ocr_events_are_typed` | R28 | unit |
| `ocr_event_payloads_carry_no_text_name_or_path` | R28 | unit (recording sink) |
| `ocr_spans_and_errors_contain_no_page_content` | R29 | unit (sentinel fixtures) |

Gates are not unit tests: R4 and R24 are proved by a committed report under
`docs/benchmarks/results/`, per BmDD.

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| O1 | OCR screening set, `dev` (clean print, pt/en), A4 @ 300 dpi | T1 CPU-only, background priority | ≤ 2.0 s/page p95 | none yet — Stage B; Stage A per-page times are contention context only |
| O2 | Same run | T1 CPU-only | ≤ 1.0 GB peak RSS added by OCR | none yet |
| O3 | Installed CPU OCR pack, models plus any runtime delta | all platforms | ≤ 150 MB | none yet; WP-2.11 Stage A sizes: PP-OCRv6 tiny 6.2 MB, medium 138.6 MB, OS component 0 MB |
| O4a | Clean slice | T1 CPU-only | ≤ 0.5 % inserted-word rate | none yet; Stage A measured 0.00 % for all three CPU finalists |
| O4b | No-text images, expanded per §8.8 | T1 CPU-only | ≤ 1 % of images producing text | none yet; Stage A had 4 pages (0/4) — too small to resolve 1 % |
| Determinism | Same pages, two runs | CPU | identical text | Stage A: identical for all five candidates |
| S2 during OCR | `sdc-s` hybrid stage | T1 CPU-only | ≤ 120 ms p95 | none yet (WP-1.7) |
| S5 during OCR | S2 under indexing ÷ idle | T1 CPU-only | ≤ 1.5 | none yet (WP-1.7) |
| I1 / I3 no regression | `sdc-s`, with and without the pack | T1 CPU-only | budgets unchanged | none yet |
| GPU pack margin | Scanned-document slice on the reference GPU | reference GPU | §8.6: +2.0 nDCG@10 **or** ≥ 25 % relative CER, with equal or lower hallucination, plus the pack's provider variants at CPU-fallback parity | **pending on a GPU host** (WP-2.11 §3 deviation 1; none of the three GPU finalists ran) |

**What Stage A did not establish.** The GPU-tier quality screen is incomplete:
PaddleOCR-VL 1.5, DeepSeek-OCR, and MiniCPM-OCR 1.0 were not run, because their
reference paths measure a harness (element-level input caps, an external serving
stack) rather than a page. No GPU number in this spec is a measurement, and no
gate may be marked Verified from Stage A evidence.

### 6.3 Inspection

- No generative role, sampling parameter, or caller-supplied prompt exists in
  the OCR traits or manifest (ADR-0021, SPEC-0005 §6.3).
- `ort` remains a direct dependency of `seeky-infer` only; the OS-native adapter
  opens no ORT session and is compiled only for its platform (ADR-0019,
  SPEC-0001-R13).
- No OCR code path contains a model id, dimension, DPI, or language list as a
  constant (P8, audit A10).
- No network client is reachable from the OCR path and no page content appears
  in any span, error, event, or statistic (R29).
- The two asset classes are the only OCR classes in the resolver, and an
  ADR-0022-forbidden licence cannot pass the provisioner gate (R1, R6).

## 7. Risks and open questions

**No question here blocks acceptance.** Q1–Q3 are the bake-off's by design and
are named so a reviewer can see the spec does not front-run them; Q5 and Q6 are
the two interface choices made in this draft, with their remedies.

| # | Question or risk | Recommendation / proposed resolution | Owner, when | Blocking? |
|---|---|---|---|---|
| Q1 | **CPU default OCR model.** Not chosen: PP-OCRv6 tiny, PP-OCRv6 medium, and `Windows.Media.Ocr` are a tie on Stage A. | WP-3.8 carries tiny and medium through the quantization matrix and measures `Windows.Media.Ocr` as the zero-download Windows challenger; the ADR selects one. Any selected CPU default must declare pt **and** en (R15) and fit O3 — 138.6 MB of a 150 MB budget leaves almost no room for a runtime delta, which argues for tiny as default and medium as a manifest variant of the same family (R2). | WP-3.8 report + ADR, then maintainer | No |
| Q2 | **OCR default on/off.** | Default `false` until the ADR (`ocr.enabled`, §4.5), so the first-run download (D2) and idle RSS (methodology R1/R2) are unaffected by this spec. | WP-3.8 + maintainer | No |
| Q3 | **GPU pack yes/no.** Unmeasured quality on this host; the three finalists need the reference GPU and PaddleOCR-VL's layout pipeline. | Ship only if the §8.6 OCR margin holds **and** the pack's CPU-fallback parity holds (R4). If it does not, the pack is dropped and this spec's GPU rows go unused — no requirement changes. | WP-3.8 on a GPU host + maintainer | No (hardware) |
| Q4 | **The OS-native component's binding and dependency.** Stage A used a Python `winsdk==1.0.0b10` harness; a Rust binding is a new dependency (licence, `deny.toml`, binary size) and `Windows.Media.Ocr` cannot be redistributed. | If the ADR selects it, WP-3.8's PR adds the binding behind `cfg(windows)` with its licence recorded and `deny.toml` updated by the orchestrator; the cross-platform path keeps the ORT family regardless, so it can never be the cross-platform default (R1, R3). | WP-3.8 + orchestrator (ADR-0022 check) | No (not selected) |
| Q5 | **`OcrEngine` return shape.** SPEC-0005 §4.2 is Implemented with `recognize_page -> String`, which cannot carry the per-page confidence SPEC-0008-R23 must persist. | Additive extension (R8, §4.1): `recognize_page_detailed` with `OcrPageText`, and `recognize_page` delegating. No existing implementation breaks; SPEC-0005 gets a changelog row and a requirement note naming this spec. The alternative — a SPEC-0008 `OcrPageRecord` with no confidence — was rejected because "when provided" then never happens for the engine that does provide it. | WP-3.8 implementation commit; SPEC-0005 owner for the amendment | No (recorded) |
| Q6 | **Schema ownership.** SPEC-0008 §4 says WP-3.8 persists the provenance as "SPEC-0009's schema addition", but SPEC-0006 owns the schema, `user_version`, and the `files` table. | Keep the addition to **two new tables** (`ocr_files`, `ocr_pages`, §4.3) and add no `files` column, so SPEC-0006's `files` contract is untouched; the `user_version` bump is recorded in SPEC-0006 by the orchestrator, which also notes the tables in its §4.1 layout. A `files.ocr_outcome` column was rejected for exactly this ownership reason. | WP-3.8 commit + orchestrator records | No (additive; SPEC-0006 owner notified) |
| Q7 | **Page cap and image-file scope.** A 2,000-page scan would spend hours behind a background lane; a cap trades recall for predictability. | `ocr.max_pages_per_file` = 500 provisional, counted in `PartialOcred { pages_skipped }` and visible in health, never silent. WP-3.8's report owns the value; if it shows real corpora exceed it, the cap rises or becomes page-priority based. Image files are page 1 (R17). | WP-3.8 report | No |
| Q8 | **Render/decode failures are permanent** (like SPEC-0008's `Timeout`/`MemoryLimit`). A single corrupt page permanently removes that page's text. | Keep permanent per page, not per file: a failed page yields `PartialOcred`, the rest of the document is searchable, and a user reindex forces a retry. Recorded here so it is reviewable; revisit with WP-3.5 fuzz data. | WP-3.8 / WP-3.5 | No |
| R-a | **O1 may not hold for medium.** Stage A's contended per-page times were 1.34 s (tiny), 13.7 s (medium), 0.46 s (OS) on 4 threads; those are 2–4× a quiet host per the report, which still leaves medium plausibly above 2.0 s. | This is a risk, not a spec change: O1 is measured in Stage B and reported honestly. A medium-size default that misses O1 cannot be the CPU default, which is an argument for tiny first (Q1). | WP-3.8 | No |
| R-b | **O4's no-text slice is too small.** Four blank pages cannot resolve a 1 % threshold (the smallest non-zero share is 25 %). | WP-3.8 expands the no-text and degraded-scan slice (methodology §8.8) before O4b is marked Verified; Stage A's 0/4 is screening evidence only. | WP-3.8 | No |
| R-c | **Retrieval impact is a proxy.** Stage A's nDCG is an anchored-phrase BM25 proxy, saturated at 1.0 for every CPU finalist; it ranks nothing. | WP-3.8 recomputes retrieval impact with `seeky-eval` on the judged scanned-document slice once WP-3.4 creates it; no retrieval claim in this spec rests on the proxy. | WP-3.8 + WP-3.4 | No |
| R-d | **Hallucination on real scans.** The Stage A slice is clean rendered prose; partial pages, photos, and bleed-through stress O4 far more, and Florence-2 base already failed the blank-page criterion. | The selected engine must pass O4a and O4b on the expanded slices before the ADR, and the transcription rule's repetition guard (SPEC-0005-R15) stays mandatory. The engine never "repairs" a page. | WP-3.8 | No |
| R-e | **The OS component's privacy is an OS contract.** `Windows.Media.Ocr` is local by design, but Seeky cannot prove the OS does not phone home. | Use only the documented local API, record the OS build in the report, and state the dependency in the third-party notices; if the maintainer is not satisfied, the ORT family is the default and the OS component is dropped (Q4). | WP-3.8 + maintainer | No |

### Conflicts recorded while drafting (ADR-0029)

1. **`OcrEngine`'s return shape (Q5).** SPEC-0005 is Implemented and its
   `recognize_page` returns `String`; SPEC-0008-R23 requires a per-page mean
   confidence that a `String` cannot carry. Higher-precedence document wins
   (SPEC-0008 is the OCR contract; SPEC-0005 is the runtime contract), so this
   spec takes the **additive** path that satisfies both and records the SPEC-0005
   amendment instead of silently dropping the confidence. No Accepted ADR is
   contradicted; the single-engine decision (ADR-0019) is preserved.
2. **Schema ownership (Q6).** SPEC-0008's comment delegates a schema addition to
   this spec while SPEC-0006 owns the schema. Resolved conservatively: new
   tables only, no change to `files`, and the orchestrator records the bump in
   SPEC-0006. Recorded so the reviewer can check that no `files` contract moved.
3. **Retrieval-impact evidence (R-c).** The merged WP-2.11 row and the screening
   report call the proxy "screening evidence only"; no requirement here depends
   on it. Recorded because a reader of the numbers might otherwise treat 1.000
   nDCG as a quality result.

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.1 | 2026-11-29 | Initial draft (Lane P14): two OCR asset classes and their licence/identity gate (R1–R6); the `OcrEngine` slot completed with per-page detail and no prompt (R7–R10); candidate selection, typed outcomes, `ImageOnly`, and unsupported languages (R11–R15); candidate-only PDF rasterization and bounded image decoding (R16–R18); per-page provenance with raster/text hashes and the selective re-OCR rule (R19–R20); an additive two-table migration (R21); OCR lane, concurrency, governor, cancellation, unload, failure isolation, events, and privacy (R22–R29). Grounded in the merged WP-2.11 Stage A report, SPEC-0008 R23/R24, and SPEC-0007's governor modes; no default selected (Q1–Q3). Status: **Draft**. |
