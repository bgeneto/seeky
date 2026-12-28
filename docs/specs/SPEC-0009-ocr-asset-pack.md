# SPEC-0009 — OCR asset pack: CPU default tier, optional GPU pack

| Field | Value |
|---|---|
| Status | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029). v0.6 adds R30 at the maintainer's direction (ADR-0058, D-0213); R30 is Implemented. v0.8 adds R35-R37 (width-bucketed `rec` micro-batches with decoded-text parity and a batch-size-1 disable path, one PDFium document handle per OCR job across pages, and `seeky-bench ocr --backend cpu\|webgpu\|auto` with separated raster, det, and rec timings) with plan `2026-12-06-performance-auto-storage-and-bench-hardening`, all `Implemented`. v0.7 adds R31–R34 with [ADR-0060](../adr/0060-incremental-ocr-passes.md) (idempotent capability-ready re-enqueue, the wall-clock pass budget, the resume cursor, pause as a counted partial), Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029); R31 is Implemented (plan S2.3); R32–R34 are Implemented (plan S4.1-S4.4). |
| Version | 0.23 ([ADR-0132](../adr/0132-indexing-waits-a-moment-after-a-search.md), plan `2026-12-27-economical-and-full-speed-modes`, step S4.9: R32), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation); 0.22 (plan `2026-12-27-sumoocr-default`, step S3.4: no requirement), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation); 0.21 (plan `2026-12-27-sumoocr-default`, step S3.5: R9, R35), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.20 ([ADR-0129](../adr/0129-a-new-ocr-model-does-not-read-pages-again.md), plan `2026-12-27-sumoocr-default`, step S1.1: R19, R20, R31, R33), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.19 (plan `2026-12-27-ocr-page-time-limit`, step S1.1: R18, R36), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.18 (plan `2026-12-27-economical-and-full-speed-modes`, step S3.2: R18), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.17 ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6: R22), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.16 (R40, plan `2026-12-25-search-ranking`; accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation)); 0.15 (`main` and the plan `2026-12-25-search-ranking` joined, 2026-12-27; both used some version numbers for different changes, see the changelog); 0.14 (plan `2026-12-25-search-ranking`, step S10.1: R17, a TIFF page has the limits of other pictures), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.13 (plan `2026-12-25-search-ranking`, [ADR-0113](../adr/0113-a-picture-is-decoded-when-its-memory-fits.md): R17, a picture is decoded for recognition only when its memory fits), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.12 (plan `2026-12-25-search-ranking`, step S2.16: R39, gray pages with 2 or 4 bits for each pixel), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.11 (plan `2026-12-25-search-ranking`, step S2.20, [ADR-0107](../adr/0107-a-page-that-is-too-large-is-made-smaller.md): R16 and R17, a page or picture that is too large is made smaller, and R33, failed pages are tried again once after an update), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.10 (plan `2026-12-25-search-ranking`, step S2.1, [ADR-0106](../adr/0106-every-file-can-be-found.md): R39, every page of a TIFF; R21, the identity of a file follows its recognized text), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.9 (plan `2026-12-25-search-ranking`: R2 loses the clause on an OS component as the CPU default, which no code has), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.8 (plan `2026-12-06-performance-auto-storage-and-bench-hardening`, R35-R37: width-bucketed `rec` batching, one PDFium parse per OCR job, and `seeky-bench ocr --backend` with separated stage timings; 0.7 plan [`2026-12-04-indexing-ocr-and-provider-speed`](../plans/2026-12-04-indexing-ocr-and-provider-speed/plan.md)) |
| Owner | Maintainer |
| Phase / work packages | Phase 2, 3 — WP-2.11 (screening handoff), WP-3.8 (bake-off, engine, pack) |
| Crates touched | `seeky-core` (OCR types, the `OcrEngine` slot, config), `seeky-infer` (ORT engine and the OS-native adapter), `seeky-extract` (candidate-page rasterization through PDFium, image decoding, the `OcrTranscriber` hand-off), `seeky-store` (the OCR provenance tables; schema owned by SPEC-0006 v3, §7.1 A-2), `seeky-engine` (OCR scheduling, outcome recording). **Not** `seeky-provision`: download, verification, install, and rollback are [SPEC-0013](SPEC-0013-provisioning-and-distribution.md)'s. |
| Governing docs | [vision](../product/vision.md) P1, P2, P3, P4, P5, P6, P7, P8; [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0021](../adr/0021-no-generative-models-in-product.md); [ADR-0022](../adr/0022-permissive-license-gate.md); [ADR-0025](../adr/0025-automatic-provider-opt-in-gpu-tier-full-speed.md); [ADR-0058](../adr/0058-large-document-work-budgets.md) (per-pass OCR budgets and resume); [architecture/indexing](../architecture/indexing.md) §2.3; [architecture/inference-and-models](../architecture/inference-and-models.md) §1–§4; [SPEC-0005](SPEC-0005-model-manifest-and-ort-adapter.md) §4.2; [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) §4; [SPEC-0007](SPEC-0007-indexing-pipeline.md) §4–§5; [SPEC-0008](SPEC-0008-document-extraction.md) R23/R24 and §5.4 |
| Benchmark gates | O1–O4 ([methodology](../benchmarks/methodology.md) §5.4), S2 and S5 while OCR runs (§5.1), I1/I3 no regression (§5.2), the §8.6 new-engine margin for the GPU pack, and §8.8 determinism |

> **Acceptance and implementation dependency.** SPEC-0008 is **Accepted v0.3**
> and is the normative source for the candidate threshold, the `OcrProvenance`
> value, and the `ImageOnly` outcome this spec builds on, so that dependency is
> satisfied. The remaining gate before implementation is the five cross-spec
> amendments in §7.1 (A-1–A-5), which land before WP-3.8's first commit and not
> before this Draft can be reviewed.

## 1. Problem and goal

A scanned PDF has no text layer, so extraction returns nothing, the file is
findable only by name, and the words on the page are invisible to search. Seeky
answers this with OCR: an **optional pack** that transcribes the visible text of
candidate pages and writes it into the index as ordinary passages, so a scanned
report, contract, or book is searchable like any other document.

WP-2.11 screened the candidate field and named finalists per tier without
choosing a winner: on the CPU tier PP-OCRv6 tiny, PP-OCRv6 medium, and
`Windows.Media.Ocr` are a statistical tie on the 2026-11-29 Stage A set
(CER 0.70 %, 0.57 %, 0.65 %; every one clean on the four blank pages and
deterministic), while the GPU tier's three finalists were **not measured** on
that host. Florence-2 was screened out: its `<OCR>` task stops at the token
bound (CER 43.8 %) and the base size emits text on **all four** blank pages.
WP-3.8 owns the remaining measurement, the default selection, and its ADR.

The model of the CPU default is chosen by an ADR, not by this spec: SumoOCR tiny in FP32
([ADR-0130](../adr/0130-cpu-ocr-default-sumoocr-tiny.md)), before that PP-OCRv6 tiny
([ADR-0049](../adr/0049-cpu-ocr-default-ppocrv6-tiny.md)). It reads Latin script only.

This spec is therefore the **contract around the choice**, not the choice:
which tiers exist and how a non-redistributed OS component fits beside them,
what an OCR engine may and may not do, when a page is a candidate, how per-page
provenance makes a re-OCR cheap, how the pack fails when it is absent, how OCR
stays inside the CPU-first budgets and behind the governor, and how nothing
about a page — pixels or text — ever leaves the machine. It is the missing half
of [SPEC-0008](SPEC-0008-document-extraction.md) R23/R24, which define the
candidate threshold, the `OcrProvenance` value, and the `ImageOnly` outcome, and
defer the engine, the pack, the writing, and the scheduling to here.

**Done means:** on a machine with the CPU OCR pack, a scanned PDF becomes
searchable at background priority within the O1–O4 budgets **as WP-3.8 measures
them**, its hits open at the right page, a change of the file reads only the pages
that actually changed, and another OCR model reads nothing again (ADR-0129); on a machine without the pack, the same
file is still findable by name, reports `ImageOnly` once, and is never retried,
never fails extraction, and never receives generated text.

## 2. Scope

- **In:** the two OCR tiers under SPEC-0013's single `OcrPack` asset class — a
  redistributed CPU default tier and an optional GPU pack — plus the
  non-redistributed OS component as a capability identity, their identity,
  licence metadata, and separation; the `OcrEngine` contract, its amendment to
  SPEC-0005, and its implementation shapes (detection + recognition, the gated
  transcription decoder, the OS API); page candidate selection and the
  `ImageOnly`/`TextOnly`-family outcomes; PDF page rasterization and image
  decoding with typed failures and limits; language coverage for pt/en and the
  unsupported-language behaviour; the OCR provenance **data contract** (the
  schema itself is SPEC-0006 v0.4 (schema step 4), §7.1 A-2) and the re-OCR rule; OCR concurrency,
  cancellation, session unloading, and the governor modes it consumes;
  O1–O4 measurement obligations; outcome reporting through the existing indexing
  events; privacy.
- **Out and owned elsewhere:** which model is the CPU default, whether OCR is on
  by default, and whether a GPU pack ships at all (WP-3.8's bake-off and ADR,
  §7 Q1–Q3); the model manifest schema, ORT sessions, parity-on-load, and the
  greedy decode loop (SPEC-0005, extended additively by §4.1 and §7.1 A-1);
  download, signature, resume, install, repair, capability state, and the
  licence refusal (SPEC-0013); extraction, normalization, chunking, language
  identification, and the provenance *value* (SPEC-0008, Accepted v0.3);
  `user_version`, migrations, the `ocr_files`/`ocr_pages` DDL, job queue, lanes,
  lane priority, cache, reconcile, memory ceiling, and governor modes (SPEC-0006
  v0.4 / SPEC-0007); stores, index generations, and channels (SPEC-0006);
  ranking, including boilerplate down-weighting (Phase 4); UI, strings, and the
  pack's Settings screen (SPEC-0014 v2); the visual pack (SPEC-0016) — an OCR'd
  page and a visual unit are complementary representations of the same file
  (ADR-0023).
- **Not in scope at all:** any generative *output or use*. OCR here is verbatim
  transcription of visible text; no caption, summary, description, answer,
  translation, or annotation is produced from a page, and no OCR text is fed to
  a generative model. A transcription-architecture model is allowed only as
  ADR-0021 decision 2 permits it — a gated transcriber, nothing more (R10).

## 3. Requirements (EARS)

Requirements are grouped by work package. WP-2.11 rows define the pack's shape
and the evidence that gates it; WP-3.8 rows define behaviour. Every threshold
marked *provisional* is owned by the WP-3.8 report and was not measured in
WP-2.11 Stage A.

| ID | WP | Requirement | Verification | Status |
|---|---|---|---|---|
| SPEC-0009-R1 | 2.11 | The engine shall expose exactly two OCR **tiers** under SPEC-0013's single `OcrPack` asset class — the CPU default tier and the optional GPU pack — and no third tier or class; an OCR implementation shall be reachable only as (a) a **redistributed asset** that SPEC-0013 installs from a signed manifest, or (b) a **non-downloadable capability identity** for an OS component that ships no files, is described only by an OS identity and a capability probe, and appears in no asset manifest, no `files[]` array, and no licence/notice record because nothing is redistributed. | inspection of the resolver and the config; unit `ocr_exposes_two_tiers_under_one_asset_class`; unit `os_component_is_a_capability_identity_not_an_asset` | Open |
| SPEC-0009-R2 | 2.11 | While a **model-backed** OCR tier is active, the engine shall load exactly one selected model family and the graphs that family needs (a detector plus recognizer, or one transcription model), all named by the WP-3.8 ADR and the model manifest, and shall never load a second family, a challenger, or a fallback of a different family **within that tier**; a GPU pack may select a different family from the CPU default. | inspection of the OCR loader (one family per tier); unit `model_backed_tier_loads_one_family_only` | Implemented (WP-3.8): `ocr-rec` manifest names one DB detector + one CTC recognizer and the loader opens exactly those two sessions |
| SPEC-0009-R3 | 2.11 | Where a GPU pack is installed, the engine shall use it only for OCR, shall never make it a dependency of the default path, shall never download or activate it without an explicit user action, and its absence or removal shall change no text-path result, no index generation, and no CPU-tier behaviour. | integration with a fake pack `gpu_pack_absence_changes_nothing`; unit `gpu_pack_is_never_selected_for_text_workloads` (fake providers); inspection: no GPU provider reaches the query or embedding path | Open |
| SPEC-0009-R4 | 2.11 | Before a GPU pack may ship, its bake-off report shall clear the [methodology](../benchmarks/methodology.md) §8.6 OCR margin over the CPU default tier on the reference GPU and pass O4a/O4b on the scanned-document slices, and every provider variant of the pack that the engine may load on CPU fallback shall transcribe the parity page set identically to the pack's reference variant (the parity-on-load rule of SPEC-0005-R17 and ADR-0019 decision 7); until all hold, the GPU pack shall not be published, offered, or installed. | benchmark gate (GPU margin, pending a GPU host); parity test `gpu_pack_variants_transcribe_parity_pages_identically` (`hw-tests`); report review | Open |
| SPEC-0009-R5 | 2.11 | This spec shall select no default: the CPU default model, the default on/off state of OCR, and the existence of a GPU pack are decided by WP-3.8's bake-off report and its ADR, and the engine shall read all three from configuration and the manifest rather than from a compiled-in constant. | inspection: no model id, size, or language list is hardcoded in `seeky-infer`/`seeky-engine` OCR code (audit A10 rule); unit `ocr_selection_comes_from_config_and_manifest` | Open |
| SPEC-0009-R6 | 2.11 | Every **redistributed** OCR asset entry (the CPU model pack and any GPU pack) shall carry in its manifest entry the SPDX identifier, the ADR-0022 status, a licence file, a notice file, the upstream URL, and the pinned revision, so that SPEC-0013-R25/R26 can refuse an entry that is missing metadata or not allowed; this spec shall add no second provisioner gate, a **review-required** asset shall be installable only through SPEC-0013's explicit review flag (so a cleared entry — dots.ocr if and when its terms are cleared — may appear that way), and an excluded candidate that is **forbidden** (OCRia, OXR-1.0, `gety-ocr-v0`) or still uncleared (dots.ocr today) shall appear in no published OCR manifest. | unit `ocr_asset_entry_carries_licence_and_notice_metadata` (fake manifest); inspection `no_forbidden_or_uncleared_candidate_appears_in_a_published_ocr_manifest`; SPEC-0013-R25/R26 own the refusal | Implemented (WP-3.8) |
| SPEC-0009-R7 | 3.8 | `OcrEngine` shall be the only entry point through which the engine obtains transcribed text; every implementation — detection + recognition on ONNX Runtime, the gated transcription decoder, and the OS-native component — shall satisfy it and shall report an `OcrCapabilityIdentity` for provenance (a model-backed engine names its asset and additionally returns `Some(ActiveModelDescriptor)`; the OS component returns `OsComponent { api, revision }` and `None`, because it has no model id, variant, tokenizer, space, or parity vectors to report); and no implementation shall add a second inference engine, because an OS OCR API is a local platform API, not a neural runtime: the default path keeps exactly one OCR engine, and an OS component that may be the CPU default therefore adds no ORT session, no parity vectors, and no redistributed model. | compile-time `Send + Sync` and trait-object assertions; inspection `cargo tree`/`deny.toml` (ORT direct in `seeky-infer`, OS binding behind `cfg(windows)`, no second runtime); unit `os_adapter_implements_ocr_engine_without_ort`; inspection `os_default_still_has_exactly_one_ocr_engine` | Open (WP-3.8 slice 1: `OcrEngine` contract, `OcrCapabilityIdentity`, and the ORT det+rec engine landed; the OS adapter tests remain) |
| SPEC-0009-R8 | 3.8 | `OcrEngine::recognize_page_detailed` shall return the page text, its lines, and the mean confidence when the engine provides scores (`None` otherwise), shall accept no prompt, temperature, or sampling parameter, and `recognize_page` shall be a **provided** method returning `recognize_page_detailed(..).text`, so the two forms cannot diverge by type and no caller can inject a transcription instruction. | compile/inspection of the provided method; unit `ocr_engine_detailed_api_is_prompt_free`; unit `recognize_page_delegates_to_detailed` (fake engine) | Implemented (WP-3.8) |
| SPEC-0009-R9 | 3.8 | For the same page pixels, engine, and preprocessing version, two transcriptions with the same provider on the same processor shall produce identical text and identical line order, on every run, including the transcription decoder's greedy decode loop. (v0.21) Another processor or the card may give another letter on a few pages, because its arithmetic differs. The padding rule of R35 v0.21 changes some text without raising `ocr.preprocessing_version`: stored pages stay and are not read again (ADR-0129 decision 4). | `hw-tests` `ocr_transcription_is_byte_identical_across_runs`; determinism row of the WP-3.8 report (§8.8) | Implemented (WP-3.8) |
| SPEC-0009-R10 | 3.8 | OCR output shall enter the index only as the **verbatim transcribed text** of a page, and the engine shall produce no caption, summary, description, answer, translation, annotation, or query text from a page or about a document; a transcription-architecture model may be used only through ADR-0021 decision 2's gate — the fixed manifest prompt, greedy decoding, a bounded output length, and the O4 hallucination gate — and only as that transcriber (`ModelRole::OcrTranscribe`), never for any other purpose and never with a caller-supplied prompt. | inspection (the only generative-architecture role in the manifest is `OcrTranscribe`; no caption/summary/answer/translation API; no prompt parameter); unit `ocr_passages_are_page_text_verbatim`; unit `ocr_never_produces_a_caption_or_summary` | Open |
| SPEC-0009-R11 | 3.8 | When a page's extractable text is below `extract.ocr.text_threshold_chars_per_page`, the engine shall treat it as an OCR candidate; while a page's extractable text is at or above that threshold, the engine shall never transcribe it, even with the pack installed, so a page never carries both a text-layer passage and an OCR duplicate of itself. | unit `page_above_threshold_is_never_ocrd`; integration `text_layer_page_gets_no_ocr_passages` | Implemented (WP-3.8) |
| SPEC-0009-R12 | 3.8 | The engine shall own the key `extract.ocr.text_threshold_chars_per_page` (provisional default 40 characters per page) and its benchmark owner, and changing it shall not create a generation, re-embed any passage, or rewrite any stored text, because the candidate mark is derived at extraction time; it may only make files re-OCR candidates on their next pass. | unit `threshold_change_creates_no_generation_and_no_reembedding`; unit `threshold_change_marks_candidates_on_the_next_pass` | Implemented (WP-3.8) |
| SPEC-0009-R13 | 3.8 | Every OCR attempt shall resolve to a typed per-page outcome — `TextLayer`, `Transcribed { chars }`, `NoText`, `UnsupportedLanguage { language }`, `ImageOnly`, or `Failed { reason }` — and a typed per-file outcome — `TextOnly`, `Ocred { pages }`, `PartialOcred { pages, pages_skipped }`, `ImageOnly`, `Unavailable { reason }`, or `Failed { reason }` — with no free-text or catch-all variant, and a page with no recognised text shall never be recorded as a failure. An attempt that ends because the file cannot be read says nothing about the page: it shall record no outcome, the pages read before it shall stay, and the job shall be tried again (SPEC-0007-R10, §5.6). | unit `page_and_file_outcomes_are_typed_and_exhaustive`; unit `blank_page_is_no_text_not_a_failure`; unit `a_page_is_not_broken_while_its_file_cannot_be_read`; unit `a_scan_waits_for_its_file`; unit `a_scan_that_gets_no_text_says_why` | Implemented (WP-3.8) |
| SPEC-0009-R14 | 3.8 | Where the OCR pack is absent, unavailable, or disabled, a candidate page shall produce no passages, its page outcome shall be `ImageOnly`, and the file shall record `ImageOnly` when the pack is absent or disabled — the SPEC-0008-R24 permanent skip — or `Unavailable { reason }` when the state is recoverable (provisioning, a missing OS language pack, an OS API absent on this build, an unsupported platform); `Unavailable` shall not skip or fail the file's extraction/index job, and a capability transition to `Ready` shall re-enqueue the candidate files without re-extracting them, using SPEC-0007's existing enqueue path with the additive `JobTrigger::CapabilityReady` (§7.1 A-3) rather than a new scheduler rule; in every case the file's row and filename entry shall be kept, no job shall be reported as an error, no page shall receive generated text, and no retry loop shall run. (v0.14) Without OCR, the stored pages of a file that changed are still compared (R40), so a page that is different loses its text. Turning OCR on again shall re-enqueue the candidate files also when the engine stayed loaded, and a file whose pass was running without an engine at that moment shall get another one. | integration `scanned_page_without_the_pack_is_image_only_and_not_retried`; unit `image_only_is_a_permanent_skip_and_unavailable_is_not`; integration `capability_becoming_ready_reenqueues_candidates_without_reextraction`; integration `a_scan_that_changed_while_ocr_was_off_is_read_when_it_is_on_again`; integration `a_scan_is_read_when_ocr_comes_back_during_its_comparison` | Implemented (WP-3.8); the `CapabilityReady` trigger clause is superseded by R31 (v0.7) |
| SPEC-0009-R15 | 3.8 | When a document's identified language is known and not in the active engine's declared language set, the engine shall record `UnsupportedLanguage` for its candidate pages, produce no passages from them, count them in health, and stop retrying until the engine or the document changes; an empty declared set means "not declared" (the `supported_languages()` default), so the page is attempted and O4 judges quality rather than every language being marked unsupported; when the language is unknown, the engine shall attempt the page and record the document language as still unknown rather than guessing from a page, and it shall run no language identifier of its own — an OCR'd document keeps `Unknown` until it is re-extracted, and a re-identification pass is deferred (SPEC-0008 v0.4, §7.1 A-5), not a second identifier here. | unit `unsupported_language_is_skipped_not_transcribed`; unit `undeclared_languages_means_attempt_not_unsupported`; unit `unknown_language_is_attempted_and_left_unknown_without_a_second_identifier`; inspection: one language identifier in the workspace | Implemented (WP-3.8) |
| SPEC-0009-R16 | 3.8 | The engine shall rasterize only candidate pages of a PDF, on demand, one page per render call through the PDFium path that `seeky-extract` already owns, using the configured DPI (provisional 300), or the highest resolution that keeps the page within `ocr.max_pixels_per_page` when the configured one does not (v0.11, ADR-0107: the size of a page is no reason to refuse it), and the manifest's declared preprocessing recipe, and shall never render the pages that are not candidates, nor hold more page images in memory than `ocr.concurrency` allows. | integration `only_candidate_pages_are_rendered` (counting renderer); unit `non_candidate_pages_never_rasterised`; unit `page_images_in_flight_never_exceed_concurrency`; unit `a_page_above_the_pixel_cap_is_drawn_smaller` | Implemented (WP-3.8; the page above the cap: ADR-0107, plan `2026-12-25-search-ranking`) |
| SPEC-0009-R17 | 3.8 | An image file shall be treated as a single-page document whose page number is 1 (a TIFF may have more pages, R39), and decoding shall accept PNG, JPEG, and WebP within the configured byte cap and at most `ocr.image.max_decoded_pixels` pixels (v0.11, ADR-0107), reduce a picture with more than `ocr.max_pixels_per_page` pixels to that number with its proportions kept, before recognition, returning the typed `UnsupportedImage`, `ImageTooLarge`, or `DecodeFailed` failures and never panicking on malformed input. The filter before recognition (SPEC-0008-R33) and the preview shall accept the same number of decoded pixels. Recognition shall also refuse as `ImageTooLarge` a picture above `ocr.max_pixels_per_page` whose header says that decoding it holds more than 200 MB at one time, before a pixel is decoded (v0.13, ADR-0113, limit O2): the buffer of the decoder, the RGB copy when one is needed (transparency is dropped in the same buffer), the coefficients of a progressive JPEG, the copy of the page that a TIFF decoder holds beside the one it gives, or the RGB picture beside the reduced one. Such a picture shall count as a failed page and stay findable by its name; it is tried again only when the file changes or after an update that raises its recipe version (R33). | unit `image_file_is_page_one`; unit `oversized_image_is_refused_by_pixel_cap`; unit `unsupported_image_format_is_typed`; unit `a_large_picture_is_reduced_not_refused`; unit `the_memory_to_decode_a_picture_follows_its_header`; unit `a_picture_that_needs_too_much_memory_is_refused_from_its_header`; unit `transparency_is_dropped_not_blended`; unit `a_tiff_page_of_any_kind_is_read_up_to_the_pixel_limit`; unit `a_large_tiff_page_is_refused_only_by_the_memory_rule`; integration `a_refused_picture_of_an_older_index_gets_its_text`; unit `the_preview_shows_a_picture_above_the_limit_of_the_recognizer`; fuzz target `ocr_image_decode_never_panics` | Implemented (WP-3.8; the reduction: ADR-0107, plan `2026-12-25-search-ranking`) |
| SPEC-0009-R18 | 3.8 | The drawing of one page of a PDF shall have a time limit: 20 s, and 40 s when it starts while the thread plan for the processor asks for EcoQoS ([ADR-0128](../adr/0128-a-scanned-page-has-its-own-time-limit.md)). The time starts before the page is loaded, and what passes between two checks of the limit counts for at most half of it, so that one long wait (the computer slept, or a preview had the library) does not end a page; a page whose drawing is finished is kept, also over its time. PDFium shall draw in slices of about 50 ms with a short sleep between them, in which the limit is checked and other threads get the lock of the library; PDFium pauses only between the objects of a page, so an object that takes longer is finished first. The picture of a page and the decoding of a picture file shall be bounded by the caps on pixels and bytes (R16, R17), which are checked before the pixels are allocated; what PDFium itself needs while it draws has no bound. A page over a limit, and a page whose reader panics, shall be a permanent typed failure of that page alone (`Timeout`, `MemoryLimit`, `Render`): the other candidate pages are read, the pass does not draw the page again for this version of the file and this engine, and a page that was given up leaves no pixels and no text. The page-to-file mapping shall be explicit: a `Failed` page beside at least one `Transcribed` page yields `PartialOcred`, a file whose candidate pages all fail yields `Failed`, and a `NoText` page is not a failure and never makes a file partial on its own. (v0.14) The previous version of a page is kept only when it is of the same version of the file; R40 removes the text of an older one. | unit `a_page_is_given_up_when_its_time_is_over`; unit `a_page_in_time_is_drawn_to_its_end`; unit `one_long_wait_does_not_use_up_the_time_of_a_page`; `hw-tests` `a_finished_page_over_its_time_keeps_its_form`; `hw-tests` `a_heavy_page_stops_at_its_limit`; `hw-tests` `pages_drawn_in_slices_have_the_same_pixels`; `hw-tests` `another_document_is_read_while_a_page_is_drawn`; unit `a_page_over_its_time_fails_alone`; unit `a_page_has_twice_the_time_in_the_economical_mode`; unit `a_page_whose_reader_panics_fails_alone`; unit `failed_pages_are_logged_with_their_reason_and_no_name`; unit `a_document_whose_reader_panicked_is_opened_again`; unit `partial_page_failures_yield_partial_ocred_and_all_page_failures_fail_the_file` | Implemented (ADR-0128, plan `2026-12-27-ocr-page-time-limit`, steps S2.1-S2.3) |
| SPEC-0009-R19 | 3.8 | Per file the engine shall persist the provenance SPEC-0008-R23 defines — engine id, engine revision, preprocessing version, and a per-page record with page number and mean confidence when provided — taking the engine id and revision from `OcrEngine::identity()` (`Asset` → model id and upstream revision; `OsComponent` → API name and OS API revision) so no fabricated model identity is stored, and shall additionally persist, per page, the raster's SHA-256 and the transcribed text's SHA-256 (this spec's addition to that value, so a changed page is identifiable); (v0.20) the row of the file names the model of the last pass that stored something, while its pages may come from different models, and nothing is stored only to name a new one; a stored record that is missing, malformed, or of an unknown shape shall be treated as absent (a re-OCR candidate) and shall never panic or abort a job. (v0.14) A store that cannot be read is not an absent record: the pass ends as after a failed write and writes nothing. A page whose stored text cannot be read neither counts nor keeps its text, so it is recognized again, alone; without an engine it is left as it is. The persisted shape and its migration are SPEC-0006 v0.4's schema step 4 (§4.3, §7.1 A-2). | unit `ocr_provenance_records_page_granularity`; unit `malformed_provenance_is_treated_as_absent`; unit `provenance_hashes_are_this_specs_addition_and_path_independent`; unit `provenance_identity_comes_from_the_engine_identity`; integration `a_read_error_of_the_store_ends_the_pass`; unit `a_read_error_of_the_store_ends_the_step`; integration `a_page_without_readable_text_is_read_again`; store `a_passage_that_cannot_be_read_does_not_fail_the_read` | Implemented (WP-3.8) |
| SPEC-0009-R20 | 3.8 | (v0.20, [ADR-0129](../adr/0129-a-new-ocr-model-does-not-read-pages-again.md)) A page has a record when a pass has finished with it: with text, without text, or as failed. A page shall be recognized only when it has no record, when its stored text cannot be read (R19), when its record is of another version of the file and either the picture differs or the page had failed (R27), or when `ocr.preprocessing_version` differs from the recorded one. A record of this version of the file and of this preprocessing shall count without a look at the page, and a page of another version of the file and of this preprocessing with the same picture shall keep its text; without an engine the preprocessing version is not compared (R40). The engine id and the engine revision shall decide nothing: when another OCR model is active, every record counts as before, no file is queued, and nothing is rendered, recognized, embedded, or written. The pages of one file may come from different models, each with its own record. The text of a changed page shall replace the old passages of that page in one transaction. What an update tries again (R33) stays as it is. | store `another_ocr_model_queues_no_file`; store `another_preprocessing_version_queues_the_file`; integration `a_new_ocr_model_leaves_read_pages_alone`; integration `a_new_ocr_model_reads_only_the_rest_of_a_long_scan`; integration `an_unchanged_picture_keeps_its_text_with_another_model`; integration `a_failed_page_waits_for_a_change_of_the_file_not_of_the_model`; integration `an_index_does_nothing_when_the_ocr_model_changes`; integration `changed_page_is_reocred_alone_and_its_old_passages_replaced`; integration `unchanged_pages_reuse_stored_text_without_engine_calls` (counting fake engine) | Implemented (v0.20; plan `2026-12-27-sumoocr-default`, S1.2 to S1.4) |
| SPEC-0009-R21 | 3.8 | Storing OCR provenance and text shall leave every existing file identity/metadata (`id`, `doc_id`, `rel_path`, `size`), passage, index-instance, and generation row unchanged (updating only `files.doc_context` for `FileClass::Document` per ADR-0081 / SPEC-0006-R56 when OCR text yields date context, the identity of the text, SPEC-0006-R71, and the ordinals of the passages of that file, SPEC-0006-R72), shall create no generation, channel, or vector (it drops the vectors of the two passages that SPEC-0006-R72 names, which the semantic lane then makes again), and shall place OCR text in the text channel as passages with `source = 'ocr'`; because the schema version rises, a previous binary refuses the store with SPEC-0006-R6's `SchemaTooNew` rather than opening it, so a downgrade uses the documented backup/restore path and in-place rollback is not claimed, while the added tables are content-harmless and require no reindex on the newer binary. (v0.14) A commit replaces the dates of a scan (SPEC-0006-R56) and may remove pages with their passages, vectors, and rows (R40). | integration `ocr_persistence_leaves_existing_rows_unchanged`; inspection `ocr_never_creates_a_generation_or_channel`; SPEC-0006 v0.4's migration test owns `SchemaTooNew` (§7.1 A-2) | Implemented (WP-3.8, amended ADR-0081) |
| SPEC-0009-R22 | 3.8 | OCR shall keep at most `ocr.concurrency` pages in flight (provisional default 1, maximum 2) and shall be scheduled as the semantic lane's work under SPEC-0007's lane model and governor modes: `paused` starts no new page, and `full_speed` shall draw and prepare the next page while the current one is recognized (at most the maximum in flight), but shall never change the tier, enable a discrete GPU for the CPU tier, or relax O1/O2. The number of threads and their cores follow the thread plan of the mode (SPEC-0007-R77). Where an OCR page's priority relative to text embedding needs its own sub-priority, SPEC-0007 defines it (§7 Q9); this spec adds no lane or priority rule. | integration with fake governor `paused_governor_starts_no_ocr_page`; integration `full_speed_raises_concurrency_but_not_the_tier`; integration `full_speed_reads_two_pages_ahead`; integration `leaving_full_speed_ends_the_extra_workers`; property `a_pass_that_draws_ahead_stores_what_one_that_does_not_stores`; unit `ocr_never_exceeds_the_configured_concurrency` | Implemented (v0.17, ADR-0125; plan `2026-12-27-economical-and-full-speed-modes`, S4.4) |
| SPEC-0009-R23 | 3.8 | While OCR is running, interactive search shall keep S2 (hybrid p95 ≤ 120 ms) and the interference ratio S5 (≤ 1.5); OCR shall hold no lock across a page transcription and shall yield between pages. | benchmark gates S2 and S5 during OCR; concurrency test `query_completes_while_an_ocr_page_is_running` | Open |
| SPEC-0009-R24 | 3.8 | The CPU default tier shall be measured and reported against O1 (≤ 2.0 s/page p95), O2 (≤ 1.0 GB peak RSS added by OCR, sampled over the OCR run and a settled post-run window with sessions loaded, then again after the idle unload), O3 (≤ 150 MB download), and both O4 criteria (≤ 0.5 % inserted-word rate; ≤ 1 % of no-text images producing text) on T1 CPU-only at background priority, and a miss shall be reported as a miss; the GPU pack's numbers shall be reported separately and never substituted for the CPU tier's. | benchmark gates O1–O4 (report); report review; the GPU-tier numbers stay *pending* until measured on a GPU host | Open |
| SPEC-0009-R25 | 3.8 | When OCR is cancelled — governor pause, shutdown, user reindex, or a stale job — the engine shall stop before the next page and inside the decoder at the manifest's `cancel_check_interval`, commit no OCR passage and no provenance for the cancelled file, and, on resume, re-transcribe only the pages that have no committed text. | integration `cancelled_ocr_leaves_no_partial_file` (fake clock, no sleeps); integration `resume_reocrs_only_uncommitted_pages` | Implemented (WP-3.8); the governor-pause clause is superseded by R34 (v0.7); cancellation is unchanged |
| SPEC-0009-R26 | 3.8 | The engine shall release OCR sessions after `ocr.session_idle_seconds` (provisional 120) of idleness and on a memory-pressure signal, shall report the cold load of the next job, and shall stay inside O2 in both states — with sessions loaded and after the idle unload. | unit with fake clock and allocator gauge `ocr_sessions_unload_on_idle_and_pressure`; integration `next_ocr_job_reloads_after_unload_and_reports_cold_load` | Implemented (WP-3.8) |
| SPEC-0009-R27 | 3.8 | If the OCR engine fails to load, fails parity-on-load, or fails at runtime, then the capability shall move to SPEC-0013-R17's `Failed { reason }`, candidate pages shall resolve to `ImageOnly` with no passages, search and indexing shall continue, the failure shall be reported once through a typed event, and the engine shall not retry the load in a loop. | integration `engine_load_failure_degrades_to_image_only`; integration `runtime_failure_is_reported_once_and_not_retried` | Implemented (WP-3.8) |
| SPEC-0009-R28 | 3.8 | OCR shall report through no separate event stream: a file's OCR work is part of its semantic-lane index job, so its progress and outcome ride SPEC-0007's `IndexerEvent` — `Progress`, `JobFinished`, and `JobOutcome::{Skipped, Failed}` with `JobErrorKind::ImageOnly` — through the `EngineEvents` sink of SPEC-0002 §4.1 (`index_progress`, `index_health`), and capability state through SPEC-0013-R17; an additive optional field on the existing variant, `IndexerEvent::JobFinished { lane, outcome, ocr: Option<OcrJobSummary> }` (§7.1 A-3), shall carry the candidate-page count, the pages OCR'd, the pages skipped, and the typed file outcome, shall be `None` for every job that ran no OCR step, and `JobOutcome` itself shall not change; no payload shall carry text, a file name, or a path. | unit `ocr_outcomes_ride_indexer_events_without_a_second_stream`; unit `ocr_job_summary_carries_no_text_name_or_path`; inspection: no second event enum | Implemented (WP-3.8) |
| SPEC-0009-R29 | 3.8 | No page pixel, transcribed text, file name, or path shall leave the machine, be written to a log, span, statistic, or event, or be sent to any service; the OS-native component shall be used only through its documented local API, and no OCR path shall open a network connection. | unit `ocr_spans_and_errors_contain_no_page_content` (sentinel fixtures); inspection: no network client in the OCR path; offline run with the network refused | Implemented (WP-3.8, inference path): spans carry counts only; later slices keep `ocr_spans_and_errors_contain_no_page_content` green |
| SPEC-0009-R30 | 3.8 | The OCR page cap shall be per pass (`max_ocr_pages_per_pass`, provisional 500): a pass shall OCR at most that many candidate pages, exclude pages that already have valid provenance, commit `PartialOcred { pages, pages_skipped }`, and leave the remaining candidate pages for a later pass; the file shall become `Ocred` only when every candidate page is committed, no page shall be OCR'd twice, and the cap shall never be a permanent skip. | unit `ocr_page_budget_is_per_pass_and_resumes`; unit `ocr_backfill_never_reprocesses_a_page`; integration `ocr_page_budget_reaches_complete_over_multiple_passes` | Implemented (ADR-0058); the page cap becomes a ceiling beside R32's time budget (v0.7) |
| | | **v0.7 (plan `2026-12-04-indexing-ocr-and-provider-speed`, [ADR-0060](../adr/0060-incremental-ocr-passes.md))** | | |
| SPEC-0009-R31 | v0.7 | When the OCR capability becomes `Ready`, the re-enqueue of R14 shall skip every candidate file that already has a pending semantic job in the active generation, and shall enqueue the others with SPEC-0007-R46's `OcrBackfill` trigger; it shall never rewrite an existing pending row or raise its trigger or priority, so a repeated transition or a restart changes no row of an already pending file. Files whose semantic job is absent or terminal while their OCR provenance is missing or stale are enqueued as before. (v0.20) The search also finds a file with a page of another version than the file, a page of an unknown version (R41), or a record of another preprocessing version; it finds no file because another model read it (R20). Which files get the pass, and are found: the reading ended with pictures only; or the file was recognized before and its reading ended empty or it has no reading job; or it was recognized before, has no text of its own, and its reading is done without an error (a renamed file) or found no file under this name (one that got its old name again). A reading that only waits does not count. | store `reocr_candidates_skips_files_already_pending_in_active_generation`; integration `repeated_capability_ready_rewrites_no_pending_row`; store `a_changed_scan_whose_reading_ended_done_is_searched_for` | Implemented (plan S2.3) |
| SPEC-0009-R32 | v0.7 | An OCR pass shall stop before its next page once the time spent since the pass started reaches `ocr.max_pass_ms` (provisional 10,000; a hidden setting clamped to 1,000–120,000, an absent or malformed value taking the default) or once it has attempted `ocr.max_pages_per_pass` pages (R30's cap, now a ceiling; a reused or already committed page does not count), whichever comes first, and shall always attempt at least one page. A pass stopped this way shall commit the pages it finished as `PartialOcred` with the remaining candidates counted as deferred, keep its job pending in place with its trigger and priority, and have its passages embedded at once. Before each page, the first one included, the pass shall also give way to searches (R23, SPEC-0007-R6). (v0.14, reworded in v0.23) The time counts from the start of the pass, the waits for searches included, and ends a pass only after a page was rendered, recognized or not; the page cap counts recognized pages only. What was compared is stored. | integration `ocr_pass_commits_incrementally_at_time_budget_and_resumes_without_redoing_pages`; unit `ocr_pass_always_commits_at_least_one_page`; unit `ocr_max_pass_ms_is_clamped_and_defaults_when_malformed`; unit `ocr_pass_yields_to_an_active_query_between_pages`; integration `the_first_page_of_a_pass_waits_for_a_search` | Implemented (plan S4.2; the first page: plan `2026-12-27-economical-and-full-speed-modes`, step S4.9) |
| SPEC-0009-R33 | v0.7 | (v0.20) A stored page of the version of the file that the pass reads (size and time of change) and of the active preprocessing version shall be folded, whichever model read it, from its provenance row and never rasterized (ADR-0058 decision 7, R30). Every other stored page is compared as in R20, and its result is stored, so a resumed pass goes on after it. A file whose stored pages all count is not opened. Total pages rasterized for a file over all its passes shall equal its candidate page count when nothing changes. When a reading is stored with a higher recipe version than the stamp that it replaces (SPEC-0008-R38), whether or not the file changed too, the same transaction shall remove the stored outcomes `Failed` of its pages, and the whole record of a recognition that failed without a page; and the recognition of the file shall count as unfinished (`partial_ocred`) while a page has no outcome, as in R39. So what failed is tried once more after an update, also when recognition is switched on later, and never again in a pass that only resumes (v0.11, ADR-0107). | integration `resumed_ocr_pass_never_rasterizes_committed_pages` (counting fake raster source); integration `changed_identity_or_content_falls_back_to_raster_hash_reuse`; integration `failed_pages_are_tried_again_once_after_an_update`; integration `a_failed_page_is_tried_again_although_the_file_was_touched`; integration `a_recognition_that_failed_as_a_whole_is_tried_again_when_recognition_comes_later` | Implemented (plan S4.1; the failed pages: ADR-0107, plan `2026-12-25-search-ranking`) |
| SPEC-0009-R34 | v0.7 | When the governor pauses, or the provider speed-test guard (SPEC-0012-R60) is taken, during an OCR pass, the pass shall stop before its next page and commit the pages it finished as `PartialOcred`, keeping its job pending, instead of discarding the pass; cancellation (shutdown, user reindex, a stale job) keeps R25's rule and commits nothing. `paused` still starts no new page (R22). (v0.14) The pause and the speed-test guard count from the first rendered page, as does a file that cannot be read any more: the pass stores what it compared. | integration `ocr_pass_paused_mid_pass_commits_completed_pages`; integration `ocr_pass_commits_completed_pages_when_benchmark_guard_is_taken` | Implemented (plan S4.2, S3.5) |
| SPEC-0009-R35 | v0.8 | (v0.21) When a page's detected line crops are recognized, the OCR engine shall pad each crop to a width that depends on that crop alone, and shall group only crops of the same padded width into one micro-batch, so that it returns the same text, line order, and mean confidence as recognizing the crops one at a time on the same page (R9). The batch size shall follow the provider (larger on a GPU tier than on the CPU tier) and shall not change what is read; a batch size of 1 shall disable batching with identical output. What may differ between processors is in R9. | unit `ocr_rec_batches_lines_by_width_bucket_with_parity` (single-crop reference on made-up lines); unit `lines_of_another_padded_width_never_share_a_batch`; unit `a_line_gets_the_same_input_tensor_alone_and_in_any_batch`; `hw-tests` `sumoocr_reads_the_same_on_processor_and_card`; `ocr_engine_detailed_api_is_prompt_free` stays green | Implemented |
| SPEC-0009-R36 | v0.8 | When several pages of one PDF are rasterized for OCR, the rasterizer shall open and parse the document once for the whole OCR job and render the requested pages from that handle, releasing it when the job ends; the page pixels, the candidate-page selection, the per-page outcomes, and the limits of R18 shall be the same for each page as if it were drawn from a document of its own, and a job that stops early (cancellation, pause, or a counted partial) shall release the handle too. | integration `pdfium_rasterizer_opens_document_once_for_multiple_pages` (counting fake document source); `only_candidate_pages_are_rendered` stays green | Implemented |
| SPEC-0009-R37 | v0.8 | `seeky-bench ocr` shall accept `--backend <cpu\|webgpu\|auto>`, select the pack that backend names (`auto` measured as SPEC-0012 selects it) instead of always loading the CPU pack, and record the raster, detection, and recognition times separately - `raster_ms`, `det_ms`, and `rec_ms` - per page and in the aggregate, in `results.json` and `summary.md`, together with the backend and provider actually used; a backend whose pack is absent shall fail with a typed error and no silent fall-back to another backend. | unit `ocr_command_parses_backend_flag_and_stage_timings`; `ocr` benchmark report fields are asserted by the same test | Implemented |
| | | **v0.9 (plan `2026-12-07-standalone-image-ocr`, [ADR-0078](../adr/0078-opt-in-standalone-image-ocr.md))** | | |
| SPEC-0009-R38 | v0.9 | Standalone image decoding (R17) shall additionally accept TIFF (its pages are R39's) and BMP within the configured byte and pixel bounds, rasterize standalone images without requiring PDFium, and apply a deterministic relevance filter to standalone-image OCR output: text with fewer than `ocr.image.min_alnum_chars` (default 12) alphanumeric characters, fewer than `ocr.image.min_words` (default 3, i.e., `> 2`) words of ≥ 2 alphanumeric characters, under 50% alphanumeric ratio among non-whitespace characters, or `mean_confidence < ocr.image.min_confidence` (default 0.45, when reported) shall resolve to `OcrPageOutcome::NoText` with zero passages persisted, filename entry kept, and provenance recorded so the file is not retried. | unit `tiff_and_bmp_decode_as_page_one`; unit `short_or_noisy_image_ocr_text_is_rejected_as_no_text`; unit `minimal_bill_or_receipt_text_is_accepted`; property `relevance_filter_invariants`; unit `image_pages_rasterizes_without_pdfium`; integration `standalone_image_irrelevant_ocr_writes_no_passages_and_is_not_retried` | Implemented (ADR-0078) |
| | | **v0.14 (plan `2026-12-26-changed-scans`)** | | |
| SPEC-0009-R40 | v0.14 | After the OCR pass that follows a change of a file, the search shall hold no text of a page that is different in this version of the file or gone from it, whether OCR is on or not; until then the text stays. A pass takes the size and time of the file before it opens it. Pages that the file does not have any more go with its first commit. Without an engine (OCR off, no pack, a load failure) it shall render only the stored pages that do not count, keep the text of a page with the same picture, remove any other, and neither render nor defer a page without a stored one; the file is then `partial_ocred` while some page has a stored one and `image_only` when none has. A file that the page reader cannot open, or without pages, loses the stored pages of other versions. A page reader library that is missing or does not load says nothing about a file: nothing is removed or recorded, and the next search finds the file again. A commit takes the old text of every page that it records, also when it has no new one. A result of a file that changed or went during the pass shall not be stored: the job starts again without counting an attempt, or ends as vanished. An index row that reaches, during the pass, the version that the pass read is not a change of the file: the result is stored, unless that version has a text of its own. Two cases have no pass: an engine without an embedding model, and a file whose format the page reader does not support or for which PDFium is missing or does not load. | integration `a_scan_that_changes_while_ocr_is_off_loses_its_old_text_and_is_read_later`; integration `a_scan_that_loses_pages_loses_their_text`; integration `a_scan_that_cannot_be_opened_any_more_loses_its_old_text`; integration `a_scan_without_content_loses_its_old_text`; integration `a_scan_that_changes_during_its_ocr_is_read_again`; integration `without_an_engine_only_stored_pages_are_compared_and_the_job_ends`; store `a_commit_removes_pages_that_are_gone`; store `a_confirmed_page_keeps_its_text_and_gets_the_new_version`; store `an_ocr_result_of_an_older_file_is_refused`; store `a_changed_file_gets_new_semantic_jobs`; integration `a_changed_scan_that_is_renamed_before_its_pass_loses_its_old_text`, `a_changed_scan_that_gets_its_old_name_again_is_read`; integration `without_the_page_reader_no_text_is_removed`; unit `a_page_reader_that_does_not_load_is_not_a_broken_file` (`seeky-extract`); unit `an_image_that_cannot_be_read_has_no_page_count`; store `a_recorded_page_without_text_takes_the_old_one` | Implemented (plan S1.2, S1.3) |
| SPEC-0009-R41 | v0.14 | A stored page of an unknown version (an index from before SPEC-0006 schema 16) shall be compared before it counts. The search for files that need OCR shall find a file with such a page that failed, or that was read before or in the same second as the last reading of the file; every other such page is compared at the next job of its file. | store `pages_of_an_unknown_version_are_compared_once` | Implemented (plan S1.2, S1.3) |
| SPEC-0009-R39 | v0.10 | A TIFF shall have as many pages as its main chain of directories holds, numbered from 1; a directory that is marked as a reduced image or as a mask is not a page. Each page shall be decoded within the bounds of R17, and recognized, stored, resumed, and counted like a page of a scanned PDF (R13, R18, R20, R30, R32, R33), with the relevance filter of R38 for each page; a hit shall name its page, and the preview shall show it. The decoder shall accept bilevel pictures in CCITT Group 3 (one- and two-dimensional) and Group 4, pictures with a palette, and gray pictures with 2 or 4 bits for each pixel (v0.12). A compression or layout that the build cannot decode shall be `UnsupportedImage`, never `DecodeFailed`, and a damaged page beside good ones shall fail alone. A TIFF that an older version recognized as one page shall be read again once (SPEC-0008-R38, a change for every file): the pages without a stored outcome are recognized, and the first one is not recognized again. That reading shall count the pages without decoding them, and when they are more than the stored recognition knows, the recognition of the file shall count as unfinished from then on (`partial_ocred`, with the new number of pages). So the other pages are also recognized when recognition is switched off, or its pack is missing, at the update, and comes later (R14). | integration `every_page_of_a_tiff_is_recognized`; unit `a_thumbnail_in_a_tiff_is_not_a_page`; unit `a_group_3_tiff_is_decoded`; unit `a_palette_tiff_is_decoded`; unit `an_unknown_tiff_compression_is_unsupported_not_damaged`; integration `a_damaged_tiff_page_fails_alone`; integration `the_preview_shows_the_page_of_a_tiff`; integration `the_other_pages_of_an_older_tiff_are_recognized_once`; integration `the_other_pages_of_a_tiff_wait_for_the_recognition` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |

Status: `Open` → `Implemented` (code and its test merged; the WP is named, for
example `Implemented (WP-3.8)`) → `Verified` (benchmark gate passed; report
linked). The commit that implements or verifies a requirement updates its row;
the header status and the [specs index](README.md#index) follow (README rule 6).

## 4. Interfaces

Signatures are normative in shape; crate placement is normative. Types live in
`seeky-core` (no `ort`, no OS bindings), implementations in the owning crate.

### 4.1 The `OcrEngine` slot, completed (SPEC-0005 amendment A-1)

SPEC-0005 §4.2 defines the slot with `descriptor` and
`recognize_page -> Result<String>`. The per-page confidence SPEC-0008-R23 must
persist, the tier and language questions, the memory-pressure release, and the
fact that the OS component has no model manifest at all cannot be expressed
through that shape, so this spec **extends** the trait additively. The full
change is listed here and in §7.1 A-1, which the SPEC-0005 owner applies as
version 1.1: four new members (`identity`, `tier`, `supported_languages`,
`unload`), `descriptor` narrowed to `Option`, `recognize_page_detailed` added as
required, and `recognize_page` turned into a provided method.

```rust
// seeky-core::infer — additive to SPEC-0005 §4.2 (A-1).
pub struct OcrLine { pub text: String, pub confidence: Option<f32> }

pub struct OcrPageText {
    pub text: String,                     // verbatim; NFC applied by the caller's normalizer
    pub lines: Vec<OcrLine>,              // reading order as the engine produced it
    pub mean_confidence: Option<f32>,     // None when the engine scores nothing
}

pub enum OcrTier { CpuDefault, GpuPack }

pub trait OcrEngine: Send + Sync {
    /// New member 1 (required): the identity used for provenance and reporting.
    /// Every engine has one, including the OS component, which has no manifest.
    /// `engine_id()`/`engine_revision()` on the enum feed SPEC-0008's provenance:
    /// `Asset` -> the model id and upstream revision; `OsComponent` -> the API
    /// name and the OS API revision (R19).
    fn identity(&self) -> &OcrCapabilityIdentity;

    /// SPEC-0005 v1.0's `descriptor` narrowed (provided, default `None`):
    /// model facts exist only for a redistributed model-backed engine. The OS
    /// component returns `None` instead of fabricating id/variant/precision/
    /// tokenizer/space/parity fields it does not have (R7).
    fn descriptor(&self) -> Option<&ActiveModelDescriptor> { None }

    /// New member 2 (default: CpuDefault).
    fn tier(&self) -> OcrTier { OcrTier::CpuDefault }

    /// New member 3 (default: empty = not declared; R15 then attempts the page and
    /// lets O4 judge rather than marking every language unsupported).
    fn supported_languages(&self) -> &[String] { &[] }

    /// v1.0 gains this required detailed form. No prompt, temperature, or sampling
    /// parameter exists on this method or anywhere in the trait.
    fn recognize_page_detailed(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<OcrPageText, InferError>;

    /// SPEC-0005 v1.0's shape, kept as a *provided* method so the two forms
    /// cannot diverge by type (R8).
    fn recognize_page(
        &self,
        image: ImageInput<'_>,
        cancel: &CancelToken,
    ) -> Result<String, InferError> {
        self.recognize_page_detailed(image, cancel).map(|page| page.text)
    }

    /// New member 4 (default: no-op): release ORT/OS sessions under memory pressure.
    fn unload(&self) {}
}
```

`ImageInput` stays SPEC-0005's (`Encoded` or `Rgb8`), so no codec type crosses
the `seeky-core` boundary. A transcription-model engine wraps the existing
`OcrTranscriber` (SPEC-0005-R15) and returns its `OcrTranscription.text` with
`mean_confidence: None`. The OS-native engine implements the same trait over its
platform API, returns `OcrCapabilityIdentity::OsComponent { api, revision }`
from `identity()`, `None` from `descriptor()`, and `mean_confidence: None` (that
API scores no lines). An ADR that one day selects the OS component as the CPU
default brings back the requirement that this tier loads no OCR graph and opens
no ORT session, with its test `os_component_tier_loads_no_graph_and_no_session`.

### 4.2 Page, file, and failure outcomes

```rust
// seeky-core::ocr
pub enum OcrPageOutcome {
    TextLayer,                                   // text above threshold; OCR not run
    Transcribed { chars: u32 },
    NoText,                                      // engine ran, found no text
    UnsupportedLanguage { language: String },
    ImageOnly,                                   // no text for this page (SPEC-0008-R24)
    Failed { reason: OcrFailure },
}

pub enum OcrFileOutcome {
    TextOnly,                                    // no candidate page
    Ocred { pages: u32 },
    PartialOcred { pages: u32, pages_skipped: u32 }, // page cap, skips, or per-page failures
    ImageOnly,                                   // pack absent/disabled: permanent skip
    Unavailable { reason: OcrUnavailableReason }, // recoverable state
    Failed { reason: OcrFailure },
}

pub enum OcrFailure { Render, Decode, EngineLoad, EngineRuntime, Timeout, MemoryLimit, Cancelled }

pub enum OcrUnavailableReason {
    PackAbsent, Disabled, LanguagePackMissing, OsApiAbsent, UnsupportedPlatform,
}

/// How the active OCR engine is identified. The OS component is not an asset:
/// it has no manifest, so its id/revision come from the capability probe.
pub enum OcrCapabilityIdentity {
    Asset { asset_id: String, revision: String },          // redistributed, SPEC-0013
    OsComponent { api: String, revision: String },         // non-downloadable, no files[]
}

impl OcrCapabilityIdentity {
    /// SPEC-0008's provenance `engine_id`: the model id, or the OS API name.
    pub fn engine_id(&self) -> &str { /* Asset => asset_id, OsComponent => api */ }
    /// SPEC-0008's provenance `engine_revision`: the upstream revision, or the
    /// OS API/build revision the probe reported.
    pub fn engine_revision(&self) -> &str { /* either revision field */ }
}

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
later without being touched (provisioning finished, OCR was enabled, an OS
language pack appeared), so it is neither a permanent skip nor an error.

### 4.3 OCR data contract (schema owned by SPEC-0006)

This section states **what** must be persisted; the normative DDL, the
`user_version` bump, and the migration are a SPEC-0006 v0.4 amendment adding
schema step 4 (§7.1 A-2), recorded by that spec's owner before WP-3.8's first
commit. No `files` column is added, and no index, generation, channel, or vector
is created. `passages.source = 'ocr'` already exists in SPEC-0006 v0.3, so the
only storage addition is the provenance pair below.

| Record | Fields | Rules |
|---|---|---|
| File-level provenance | file id, engine id, engine revision, preprocessing version, typed file outcome, pages total, pages OCR'd, updated-at | One row per file with OCR provenance; replaced on re-OCR; no text and no pixel bytes |
| Page-level provenance | file id, page (1-based; an image file is page 1, a TIFF can have more: R39), engine id, engine revision, preprocessing version, mean confidence (nullable), raster SHA-256, text SHA-256, characters, updated-at | `(file_id, page)` unique, so a re-OCR replaces; the hashes are this spec's addition to SPEC-0008-R23's value (R19) |
| Page-level provenance | file id, page (1-based; an image file is page 1), engine id, engine revision, preprocessing version, mean confidence (nullable), raster SHA-256, text SHA-256, characters, updated-at, source size and source time of change (nullable: not known; SPEC-0006-R80) | `(file_id, page)` unique, so a re-OCR replaces; the hashes are this spec's addition to SPEC-0008-R23's value (R19) |

OCR text itself is not stored in these rows: it is the passages with
`source = 'ocr'` in the text channel (R21). The `engine_id`/`engine_revision`
values are `OcrEngine::identity().engine_id()` and `.engine_revision()`, so the
OS component stores the API name and OS API revision rather than a model id
(R19).

### 4.4 Reporting through the existing indexing events

There is **no** `OcrEvent` stream and no second event enum (R28). OCR work is
part of the file's semantic-lane index job: SPEC-0007 (Accepted, v0.4) has
exactly the lanes `Fast`, `Semantic`, and `Visual`, and a semantic job already
carries the generation it fills, so an OCR pass is that job's work for the file's
current generation and not a fourth lane. Consequently:

- progress and outcomes use SPEC-0007's `IndexerEvent` (`Progress`,
  `JobFinished`, `JobOutcome::{Skipped, Failed}`), including
  `JobErrorKind::ImageOnly` for the permanent skip;
- the per-file OCR detail is one **additive optional field on the existing
  variant** (SPEC-0007 v0.5, §7.1 A-3). `JobOutcome` is unchanged; the field is
  `None` for a fast-lane or visual-lane job and for any job that ran no OCR step:

```rust
// seeky-core (new type, carried by SPEC-0007's JobFinished).
pub struct OcrJobSummary {
    pub pages_total: u32,          // candidate pages for this file, not the PDF page count
    pub pages_ocrd: u32,
    pub pages_skipped: u32,
    pub pages_deferred: u32,       // left for a later pass (ADR-0058); 0 when none
    pub outcome: OcrFileOutcome,   // no text, no name, no path
}

// SPEC-0007 v0.5, the only shape change:
// pub enum IndexerEvent {
//     JobFinished { lane: Lane, outcome: JobOutcome, ocr: Option<OcrJobSummary> },
//     ...
// }
```

A `Done` job may carry `OcrJobSummary { outcome: Unavailable { .. } }`: the text
layer was indexed, the OCR step was deferred, and the file is not a skip
(§5.2). A `Skipped { reason: ImageOnly }` job (no pack at all) carries no summary,
because there was no OCR attempt to summarise;

- the `Ready` re-enqueue of R14 uses SPEC-0007's existing enqueue path with the
  additive `JobTrigger::CapabilityReady` (A-3): no new scheduling rule, no new
  lane, no new priority field;
- capability state is SPEC-0013-R17's (`Unavailable`/`Provisioning`/`Ready`/
  `Failed`), surfaced through health, so a capability change needs no OCR event;
- the events reach the shell through `EngineEvents` (SPEC-0002 §4.1,
  `index_progress`/`index_health`), never through a new channel.

### 4.5 Config keys

| Key | Default | Owner |
|---|---|---|
| `extract.ocr.text_threshold_chars_per_page` | 40 | SPEC-0009 (WP-3.8), R12 |
| `ocr.enabled` | `true` ([ADR-0049](../adr/0049-cpu-ocr-default-ppocrv6-tiny.md)) | WP-3.8 + maintainer (§7 Q2, resolved) |
| `ocr.concurrency` | 1 (max 2) | WP-3.8 report (R22) |
| `ocr.page_dpi` | 300 | WP-3.8 report (R16) |
| `ocr.preprocessing_version` | 1 | this spec (R19) |
| `ocr.max_pixels_per_page` | 16 777 216: what the recognizer gets. A larger page is drawn, and a larger picture reduced, to this number | WP-3.8 report (R16, R17) |
| `ocr.image.max_decoded_pixels` | 40 000 000 (provisional). Recognition also refuses a picture above `ocr.max_pixels_per_page` that needs more than 200 MB to be decoded (fixed) | [ADR-0107](../adr/0107-a-page-that-is-too-large-is-made-smaller.md), [ADR-0113](../adr/0113-a-picture-is-decoded-when-its-memory-fits.md) (R17) |
| `ocr.max_pages_per_pass` | 500 per pass (ADR-0058's `max_ocr_pages_per_pass`; from v0.7 a ceiling beside `ocr.max_pass_ms`, R32). The engine also reads the retired `ocr.max_pages_per_file` when the new key is absent. (v0.7 corrects the key name to the one the code reads; v0.6 wrote `ocr.max_ocr_pages_per_pass`.) | ADR-0058 / WP-3.8 report (§7 Q7) |
| `ocr.max_pass_ms` | 10 000 per pass, clamped to 1 000–120 000, hidden (v0.7, R32) | [ADR-0060](../adr/0060-incremental-ocr-passes.md) / plan step S4.5 report |
| `ocr.session_idle_seconds` | 120 | WP-3.8 report (R26) |

## 5. Behavior details

### 5.1 From a file to searchable OCR passages

```text
extract (SPEC-0008) ──► per page: text ≥ threshold? ──yes──► TextLayer, no OCR
                                  │ no
                                  ▼
                    candidate page (derived mark)
                                  │
       capability ready? ──no──► ImageOnly / Unavailable (no text, no error) ─┐
                │ yes                                                        │
                ▼                                                            │
      language supported? ──no──► UnsupportedLanguage (skip, counted)        │
                │ yes                                                       │
                ▼                                                           │
   raster (candidate pages only) ──► OcrEngine ──► text ──► passages          │
                │                              (source = 'ocr')              │
                └──► page/file provenance rows (R19) ────────────────────────┘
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
  (SPEC-0008-R24). Installing the pack or enabling OCR is a state change, and the file becomes a candidate again without being
  re-extracted; `Unavailable` is recorded instead of `ImageOnly` whenever the
  blocking state is expected to clear by itself (a download in progress, a
  missing OS language pack, an OS build without the API), so health never
  confuses "cannot" with "not yet". `Unavailable` never turns the file's
  extraction/index job into a skip or a failure: the text layer is indexed as
  usual, the OCR step is deferred, and a capability transition to `Ready`
  re-enqueues the candidates through `JobTrigger::CapabilityReady` (R14, A-3).
- **Per-pass page budget (ADR-0058, R30, Open).** The candidate list is ordered
  deterministically, pages with valid provenance are excluded, and at most
  `max_ocr_pages_per_pass` pages are transcribed in one pass. A pass that leaves
  candidates commits `PartialOcred { pages, pages_skipped }`, keeps the job
  pending for the next pass, and never becomes a permanent skip. The file is
  `Ocred` only when every candidate page has committed text; a page with valid
  provenance is never OCR'd twice.
- **Wall-clock pass budget and resume cursor (v0.7; R31–R34,
  ADR-0060).** A pass also stops at `ocr.max_pass_ms` (after at least one
  page), so a large scan commits about every 10 s on any hardware; a resumed
  pass starts at the first page without provenance and never rasterizes a
  committed page; a pause or the speed-test guard keeps the pages finished;
  and the capability-ready re-enqueue skips files already pending and uses
  SPEC-0007-R46's `OcrBackfill`, so OCR backfill waits behind text work.

### 5.3 The re-OCR rule

A stored page counts when it is of the version of the file that the pass reads
(its size and time of change) and of the active preprocessing version. Which
model read it does not matter (ADR-0129): recognized text is plain text, and
nothing compares the output of two OCR models. The pass takes each page by one
rule:

1. a page that counts keeps its text and is not rendered;
2. any other stored page of the active preprocessing version is rendered; when
   its picture is the same, its text stays and it gets the new version, without
   a call of the engine (R20). A page that had failed is not kept;
3. every other page is recognized, and replaces what was stored, in one writer
   transaction, so a search never sees two generations of the same page.

Pages that the file does not have any more go with the first commit. Without an
engine the preprocessing version is not compared (R40), only rules 1 and 2 run, and a stored page that rule 2 does not keep is
removed (R40). A stored page whose text cannot be read is taken by rule 3, and
without an engine it stays as it is (R19). Another OCR model therefore costs
nothing for what is already read, a higher preprocessing version costs one pass
over all scans, over as many runs as the limits need, and a re-saved scan costs
a rendering of each page and the recognition of the changed ones.

### 5.4 Resource behavior

- **One page at a time by default.** The Stage A per-page times were taken under
  contention and are context only; O1 is a Stage B measurement. The concurrency
  default of 1 exists so that a 4-thread CPU budget is not spent re-optimizing
  a pipeline that is already budget-bound, and the maximum of 2 exists so
  `full_speed` has something to raise.
- **Search preemption is structural.** A page transcription holds no store
  lock; the writer commits per file; the governor's pause is checked between
  pages. S2 and S5 are gates (R23), not aspirations.
- **Memory.** O2 is a ceiling on the peak RSS *added* by OCR, measured over the
  run and a settled post-run window with sessions loaded, and again after the
  idle unload (R24, R26). Page images are the only additional large allocation,
  and `ocr.concurrency` bounds them; sessions are dropped after idleness and on
  pressure, which is what keeps a 138.6 MB recognizer from being resident
  forever in a background app.
- **Determinism.** Every selected engine is deterministic by manifest rule
  (SPEC-0005-R15 for transcription models; detection + recognition and the OS
  API are deterministic in their own right). Determinism is reported, not
  assumed (R9).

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
| Provisioning, missing OS language pack, OS API absent, unsupported platform | `ImageOnly` | `Unavailable { reason }` | No, until the state changes |
| Language not supported by the engine | `UnsupportedLanguage` | `PartialOcred` with a skip count | No, until the engine or document changes |
| The file cannot be read: another program holds it, or its disk or network folder went away | none | none; the pages read before stay, as a counted partial | Yes, by SPEC-0007-R10 and, when the disk is back, by R75 there; the next try goes on after these pages |
| The system does not let Seeky open the file | none | none | No, until the file changes |
| Render or decode failure, some pages succeeded | `Failed { Render/Decode }` | `PartialOcred` | No (permanent page, §7 Q8) |
| Render or decode failure, every candidate page failed | `Failed { Render/Decode }` | `Failed` | No (permanent page, §7 Q8) |
| Time limit or pixel cap, some pages transcribed | `Failed { Timeout/MemoryLimit }` | `PartialOcred` | No (permanent page, R18) |
| Time limit or pixel cap, every candidate page failed | `Failed { Timeout/MemoryLimit }` | `Failed` | No (permanent page, R18) |
| Engine load or parity failure | `ImageOnly` | `Unavailable`/`Failed` | No retry loop; a new session may try once |
| Cancellation | `Failed { Cancelled }` (not committed) | none | Yes, on resume, unchanged pages only |

A `NoText` page is not a failure and never makes a file `PartialOcred` on its
own (R18).

## 6. Acceptance

### 6.1 Tests

Written **before** implementation, hardware-free unless marked `hw-tests`.
Fixtures are synthetic and committed: a two-page scanned PDF built from
public-domain text (ADR-0022), a one-page PNG, a malformed image, a PNG above the
pixel cap, and blank pages. OCR *quality* is a benchmark gate, never a unit test.
Tests that belong to an amendment in §7.1 are named there and not repeated here.

| Test | Requirements | Layer |
|---|---|---|
| `ocr_exposes_two_tiers_under_one_asset_class` | R1 | unit |
| `os_component_is_a_capability_identity_not_an_asset` | R1 | unit |
| `model_backed_tier_loads_one_family_only` | R2 | unit |
| `gpu_pack_absence_changes_nothing` | R3 | integration (fake pack) |
| `gpu_pack_is_never_selected_for_text_workloads` | R3 | unit (fake providers) |
| `gpu_pack_variants_transcribe_parity_pages_identically` | R4 | `hw-tests` |
| `ocr_selection_comes_from_config_and_manifest` | R5 | unit |
| `ocr_asset_entry_carries_licence_and_notice_metadata` | R6 | unit (fake manifest) |
| `no_forbidden_or_uncleared_candidate_appears_in_a_published_ocr_manifest` | R6 | inspection |
| `os_adapter_implements_ocr_engine_without_ort` | R7 | unit + inspection |
| `os_engine_identity_is_os_component_and_descriptor_is_none` | R7 | unit |
| `os_default_still_has_exactly_one_ocr_engine` | R7 | inspection |
| `ocr_engine_detailed_api_is_prompt_free` | R8 | compile/inspection |
| `recognize_page_delegates_to_detailed` | R8 | unit |
| `ocr_transcription_is_byte_identical_across_runs` | R9 | `hw-tests` |
| `ocr_passages_are_page_text_verbatim` | R10 | unit |
| `ocr_never_produces_a_caption_or_summary` | R10 | unit + inspection |
| `page_above_threshold_is_never_ocrd` | R11 | unit |
| `text_layer_page_gets_no_ocr_passages` | R11 | integration |
| `threshold_change_creates_no_generation_and_no_reembedding` | R12 | integration (counting embedder) |
| `threshold_change_marks_candidates_on_the_next_pass` | R12 | unit |
| `page_and_file_outcomes_are_typed_and_exhaustive` | R13 | unit |
| `blank_page_is_no_text_not_a_failure` | R13 | unit |
| `a_page_is_not_broken_while_its_file_cannot_be_read`, `a_scan_waits_for_its_file`, `a_scan_that_gets_no_text_says_why` | R13 (v0.10) | unit |
| `scanned_page_without_the_pack_is_image_only_and_not_retried` | R14 | integration |
| `image_only_is_a_permanent_skip_and_unavailable_is_not` | R14 | unit |
| `capability_becoming_ready_reenqueues_candidates_without_reextraction` | R14 | integration (fake capability probe) |
| `unsupported_language_is_skipped_not_transcribed` | R15 | unit |
| `undeclared_languages_means_attempt_not_unsupported` | R15 | unit |
| `unknown_language_is_attempted_and_left_unknown_without_a_second_identifier` | R15 | unit |
| `only_candidate_pages_are_rendered` | R16 | integration (counting renderer) |
| `non_candidate_pages_never_rasterised` | R16 | unit |
| `page_images_in_flight_never_exceed_concurrency` | R16 | unit |
| `image_file_is_page_one` | R17 | unit |
| `oversized_image_is_refused_by_pixel_cap` | R17 | unit |
| `the_memory_to_decode_a_picture_follows_its_header` | R17 | unit |
| `a_picture_that_needs_too_much_memory_is_refused_from_its_header` | R17 | unit |
| `transparency_is_dropped_not_blended` | R17 | unit |
| `a_tiff_page_of_any_kind_is_read_up_to_the_pixel_limit` | R17 | unit |
| `a_large_tiff_page_is_refused_only_by_the_memory_rule` | R17 | unit |
| `unsupported_image_format_is_typed` | R17 | unit |
| `ocr_image_decode_never_panics` | R17 | fuzz |
| `a_page_is_given_up_when_its_time_is_over`, `a_page_in_time_is_drawn_to_its_end`, `one_long_wait_does_not_use_up_the_time_of_a_page` | R18 | unit (fake clock) |
| `a_page_over_its_time_fails_alone`, `a_page_has_twice_the_time_in_the_economical_mode`, `a_page_whose_reader_panics_fails_alone`, `failed_pages_are_logged_with_their_reason_and_no_name` | R18 | unit (fake rasterizer) |
| `a_document_whose_reader_panicked_is_opened_again` | R18 | unit (fake document) |
| `a_finished_page_over_its_time_keeps_its_form`, `a_heavy_page_stops_at_its_limit`, `pages_drawn_in_slices_have_the_same_pixels`, `another_document_is_read_while_a_page_is_drawn` | R18 | `hw-tests` (PDFium) |
| `partial_page_failures_yield_partial_ocred_and_all_page_failures_fail_the_file` | R18 | unit |
| `ocr_provenance_records_page_granularity` | R19 | unit |
| `malformed_provenance_is_treated_as_absent` | R19 | unit |
| `provenance_hashes_are_this_specs_addition_and_path_independent` | R19 | unit |
| `provenance_identity_comes_from_the_engine_identity` | R19 | unit |
| `another_ocr_model_queues_no_file`, `another_preprocessing_version_queues_the_file`, `coverage_counts_the_pages_of_every_model` | R20 (v0.20) | store |
| `a_new_ocr_model_leaves_read_pages_alone`, `a_new_ocr_model_reads_only_the_rest_of_a_long_scan`, `an_unchanged_picture_keeps_its_text_with_another_model`, `a_failed_page_waits_for_a_change_of_the_file_not_of_the_model` | R20 (v0.20) | integration (counting fake engine) |
| `an_index_does_nothing_when_the_ocr_model_changes` | R20 (v0.20) | integration (whole engine) |
| `changed_page_is_reocred_alone_and_its_old_passages_replaced` | R20 | integration |
| `unchanged_pages_reuse_stored_text_without_engine_calls` | R20 | integration (counting fake engine) |
| `ocr_persistence_leaves_existing_rows_unchanged` | R21 | integration |
| `ocr_never_creates_a_generation_or_channel` | R21 | inspection |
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
| `ocr_outcomes_ride_indexer_events_without_a_second_stream` | R28 | unit (recording `EngineEvents`) |
| `ocr_job_summary_carries_no_text_name_or_path` | R28 | unit (recording `EngineEvents`) |
| `ocr_spans_and_errors_contain_no_page_content` | R29 | unit (sentinel fixtures) |
| `ocr_page_budget_is_per_pass_and_resumes`, `ocr_backfill_never_reprocesses_a_page`, `ocr_page_budget_reaches_complete_over_multiple_passes` | R30 | unit / integration |
| `reocr_candidates_skips_files_already_pending_in_active_generation` | R31 (v0.7) | store |
| `repeated_capability_ready_rewrites_no_pending_row` | R31 (v0.7) | integration |
| `ocr_pass_commits_incrementally_at_time_budget_and_resumes_without_redoing_pages` | R32 (v0.7) | integration (fake clock) |
| `ocr_pass_always_commits_at_least_one_page`, `ocr_max_pass_ms_is_clamped_and_defaults_when_malformed`, `ocr_pass_yields_to_an_active_query_between_pages` | R32 (v0.7) | unit |
| `resumed_ocr_pass_never_rasterizes_committed_pages`, `changed_identity_or_content_falls_back_to_raster_hash_reuse` | R33 (v0.7) | integration (counting fake raster source) |
| `ocr_pass_paused_mid_pass_commits_completed_pages`, `ocr_pass_commits_completed_pages_when_benchmark_guard_is_taken` | R34 (v0.7) | integration (fake governor) |
| `ocr_rec_batches_lines_by_width_bucket_with_parity` | R35 (v0.8) | unit (`hw-tests` for the model-backed tiers) |
| `lines_of_another_padded_width_never_share_a_batch`, `a_line_gets_the_same_input_tensor_alone_and_in_any_batch` | R35 (v0.21) | unit |
| `sumoocr_reads_the_same_on_processor_and_card` | R9, R35 (v0.21) | `hw-tests` |
| `pdfium_rasterizer_opens_document_once_for_multiple_pages` | R36 (v0.8) | integration (counting fake document source) |
| `ocr_command_parses_backend_flag_and_stage_timings` | R37 (v0.8) | unit (`seeky-bench`) |
| `every_page_of_a_tiff_is_recognized`, `a_damaged_tiff_page_fails_alone`, `the_preview_shows_the_page_of_a_tiff`, `the_other_pages_of_an_older_tiff_are_recognized_once` | R39 (v0.10) | integration |
| `a_thumbnail_in_a_tiff_is_not_a_page`, `a_group_3_tiff_is_decoded`, `a_palette_tiff_is_decoded`, `an_unknown_tiff_compression_is_unsupported_not_damaged` | R39 (v0.10) | unit |
| `changed_scan_longer_than_one_pass_is_compared_page_by_page` | R33, R20 (v0.14) | integration (counting fake raster source) |
| `a_failed_page_of_a_changed_scan_is_read_again` | R27, R20 (v0.14) | integration |
| `a_page_of_a_changed_scan_is_rendered_once` | R32, R34 (v0.14) | integration (fake clock, fake governor) |
| `without_an_engine_only_stored_pages_are_compared_and_the_job_ends` | R14, R40 (v0.14) | integration |
| `a_scan_that_changed_while_ocr_was_off_is_read_when_it_is_on_again`, `a_scan_is_read_when_ocr_comes_back_during_its_comparison`, `a_scan_that_changes_while_ocr_is_off_loses_its_old_text_and_is_read_later`, `a_scan_that_loses_pages_loses_their_text`, `a_scan_that_cannot_be_opened_any_more_loses_its_old_text`, `a_scan_without_content_loses_its_old_text`, `a_scan_that_changes_during_its_ocr_is_read_again` | R14, R40 (v0.14) | integration (engine) |
| `a_commit_removes_pages_that_are_gone`, `a_confirmed_page_keeps_its_text_and_gets_the_new_version`, `an_ocr_result_of_an_older_file_is_refused`, `a_result_of_the_version_that_the_index_reached_meanwhile_is_stored`, `a_changed_file_gets_new_semantic_jobs`, `pages_of_an_unknown_version_are_compared_once` | R40, R41 (v0.14) | store |
| `a_changed_scan_that_is_renamed_before_its_pass_loses_its_old_text`, `a_changed_scan_that_gets_its_old_name_again_is_read`, `without_the_page_reader_no_text_is_removed`, `a_read_error_of_the_store_ends_the_pass`, `a_page_without_readable_text_is_read_again` | R19, R40 (v0.14) | integration (engine) |
| `a_changed_scan_whose_reading_ended_done_is_searched_for`, `a_passage_that_cannot_be_read_does_not_fail_the_read`, `a_recorded_page_without_text_takes_the_old_one` | R19, R31, R40 (v0.14) | store |
| `a_read_error_of_the_store_ends_the_step` (`seeky-engine`), `a_page_reader_that_does_not_load_is_not_a_broken_file` (`seeky-extract`) | R19, R40 (v0.14) | unit |

Gates are not unit tests: R4 and R24 are proved by a committed report under
`docs/benchmarks/results/`, per BmDD. The schema and event-payload tests owned by
the §7.1 amendments (`SchemaTooNew`, the additive `OcrJobSummary` field) live in
SPEC-0006 v0.4 and SPEC-0007 v0.5 respectively.

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| O1 | OCR screening set, `dev` (clean print, pt/en), A4 @ 300 dpi | T1 CPU-only, background priority | ≤ 2.0 s/page p95 | T1: none yet. T2, 2026-12-28: 365 ms on the processor, 254 ms on the graphics card ([report](../benchmarks/results/2026-12-28-ocr-search-effect/report.md)) |
| O2 | Same run, plus a settled post-run window with sessions loaded and a second sample after the idle unload | T1 CPU-only | ≤ 1.0 GB peak RSS added by OCR | T1: none yet. T2, 2026-12-28: 700 MB on the processor, 536 MB on the graphics card, without the sample after the idle unload ([report](../benchmarks/results/2026-12-28-ocr-search-effect/report.md)) |
| O3 | Installed CPU OCR pack, models plus any runtime delta | all platforms | ≤ 150 MB | 4.3 MB (SumoOCR tiny in FP32); WP-2.11 Stage A sizes: PP-OCRv6 tiny 6.2 MB, medium 138.6 MB, OS component 0 MB |
| O4a | Clean slice | T1 CPU-only | ≤ 0.5 % inserted-word rate | T1: none yet. T2, 2026-12-28: 0.00 % on 40 clean pages ([report](../benchmarks/results/2026-12-28-ocr-search-effect/report.md)); Stage A measured 0.00 % for all three CPU finalists |
| O4b | No-text images, expanded per §8.8 | T1 CPU-only | ≤ 1 % of images producing text | T1: none yet. T2, 2026-12-28: 0 of 60, which cannot resolve 1 % either ([report](../benchmarks/results/2026-12-28-ocr-search-effect/report.md)); Stage A had 4 pages (0/4) |
| Determinism | Same pages, two runs | CPU | identical text | Stage A: identical for all five candidates |
| S2 during OCR | `sdc-s` hybrid stage | T1 CPU-only | ≤ 120 ms p95 | none yet (WP-1.7) |
| S5 during OCR | S2 under indexing ÷ idle | T1 CPU-only | ≤ 1.5 | none yet (WP-1.7) |
| I1 / I3 no regression | `sdc-s`, with and without the pack | T1 CPU-only | budgets unchanged | none yet |
| GPU pack margin | Scanned-document slice on the reference GPU | reference GPU | §8.6: +2.0 nDCG@10 **or** ≥ 25 % relative CER, with equal or lower hallucination, plus the pack's provider variants at CPU-fallback parity | **pending on a GPU host** (WP-2.11 §3 deviation 1; none of the three GPU finalists ran) |

**What Stage A did not establish.** The GPU-tier quality screen is incomplete:
PaddleOCR-VL 1.5, DeepSeek-OCR, and MiniCPM-OCR 1.0 were not run, because their
reference paths measure a harness (element-level input caps, an external serving
stack) rather than a page. No GPU number in this spec is a measurement, and no
gate may be marked Verified from Stage A evidence. The Stage A CPU-tier numbers
are screening context; only the Stage B rows above count as gates.

### 6.3 Inspection

- The only generative-architecture role in the manifest is
  `ModelRole::OcrTranscribe`, used solely as the gated transcriber of
  SPEC-0005-R15 (fixed prompt, greedy, bounded, repetition guard); no caption,
  summary, answer, or translation API exists and no caller can supply a prompt
  (ADR-0021, R10).
- `ort` remains a direct dependency of `seeky-infer` only; the OS-native adapter
  opens no ORT session, adds no runtime, and is compiled only for its platform,
  so the default path keeps exactly one OCR engine (ADR-0019, SPEC-0001-R13, R7).
- Every `OcrEngine` reports an `OcrCapabilityIdentity`, and only a model-backed
  engine returns `Some(ActiveModelDescriptor)`; the OS adapter returns
  `OsComponent { .. }` and `None`, so no manifest field is fabricated (R7, R19).
- No OCR code path contains a model id, dimension, DPI, or language list as a
  constant (P8, audit A10).
- No network client is reachable from the OCR path and no page content appears
  in any span, error, event, or statistic (R29).
- There are two OCR tiers under one `OcrPack` class, one language identifier in
  the workspace, and one event stream — no second tier, no second identifier, no
  second `OcrEvent` enum (R1, R15, R28).

## 7. Risks and open questions

**No question here blocks acceptance.** Q1–Q3 are the bake-off's by design;
Q5–Q9 are the cross-spec decisions, each with a named amendment in §7.1.

| # | Question or risk | Recommendation / proposed resolution | Owner, when | Blocking? |
|---|---|---|---|---|
| Q1 | **CPU default OCR model.** Resolved: ADR-0049 chose PP-OCRv6 tiny, ADR-0130 replaced it by SumoOCR tiny in FP32. At the time of this question: not chosen, PP-OCRv6 tiny, PP-OCRv6 medium, and `Windows.Media.Ocr` are a tie on Stage A. | WP-3.8 carries tiny and medium through the quantization matrix and measures `Windows.Media.Ocr` as the zero-download Windows challenger; the ADR selects one. Any selected CPU default must declare pt **and** en (R15) and fit O3 — 138.6 MB of a 150 MB budget leaves almost no room for a runtime delta, which argues for tiny as default and medium as a manifest variant of the same family (R2). | WP-3.8 report + ADR, then maintainer | No |
| Q2 | **OCR default on/off.** | Default `false` until the ADR (`ocr.enabled`, §4.5), so the first-run download (D2) and idle RSS (methodology R1/R2) are unaffected by this spec. | WP-3.8 + maintainer | No |
| Q3 | **GPU pack yes/no, and its family.** Unmeasured quality on this host; the three finalists need the reference GPU and PaddleOCR-VL's layout pipeline. All three are **different families** from the CPU default. | Ship only if the §8.6 OCR margin holds **and** the pack's CPU-fallback parity holds (R4). A pack of a different family is allowed because R2's one-family rule is **per tier**; if the pack does not clear the margin, it is dropped and this spec's GPU rows go unused. | WP-3.8 on a GPU host + maintainer | No (hardware) |
| Q4 | **The OS-native component as the CPU default, its binding, and its dependency.** Stage A used a Python `winsdk==1.0.0b10` harness; a Rust binding is a new dependency (licence, `deny.toml`, binary size), the component cannot be redistributed, and Stage A measured it on the same footing as the models. | The OS component **may** be the CPU default (R7: it is a platform API, not a second inference engine) but only if the ADR selects it and it clears O1–O4; its identity is a capability (`OcrCapabilityIdentity::OsComponent`), not an asset (R1, §7.1 A-4), so no manifest entry, no `files[]`, and no licence/notice record is fabricated for it. WP-3.8's PR adds the binding behind `cfg(windows)` with its licence recorded and `deny.toml` updated by the orchestrator. | WP-3.8 + orchestrator (ADR-0022 check) | No (not selected) |
| Q5 | **`OcrEngine` amendment.** SPEC-0005 §4.2 is Implemented (v1.0) with `descriptor -> &ActiveModelDescriptor` and `recognize_page -> String`; confidence, tier, language, session release, and an identity the OS component can actually supply need more. | §4.1/§7.1 A-1 list every member with its default: `identity()` required (the provenance source), `descriptor()` narrowed to `Option` with default `None`, `tier()` → `CpuDefault`, `supported_languages()` → `&[]`, `unload()` → no-op, `recognize_page_detailed()` required, and `recognize_page` as a delegating **provided** method. SPEC-0005 goes to v1.1 with that changelog row; no existing implementation exists to break, and no sampling or prompt API is added. | SPEC-0005 owner applies A-1; WP-3.8 implements | No (recorded) |
| Q6 | **Schema ownership.** SPEC-0008 delegates the provenance storage to SPEC-0009, but SPEC-0006 owns the schema, `user_version`, and the `files` table. | This spec keeps only the **data contract** (§4.3); the DDL, `user_version` 4, the migration, and the `SchemaTooNew` test are a SPEC-0006 v0.4 amendment (§7.1 A-2). Two new tables, no `files` column, no generation/channel/vector; a v3 binary cannot open a v4 store (R21), so no in-place rollback is claimed. | SPEC-0006 owner applies A-2; WP-3.8 implements | No (recorded) |
| Q7 | **Page cap and image-file scope.** A 2,000-page scan would spend hours behind a background lane; a cap trades recall for predictability. | `ocr.max_pages_per_file` = 500 provisional, counted in `PartialOcred` and visible in health, never silent. WP-3.8's report owns the value. Image files are page 1 (R17). | WP-3.8 report | No |
| Q8 | **Render/decode failures are permanent per page.** A single corrupt page permanently removes that page's text. | Permanent per page, not per file: a failed page beside a success yields `PartialOcred`, the rest of the document is searchable, and a failed page is tried again when the file changes, by an update (R33), or with another preprocessing version (v0.20; a reindex by the user passes over a file that did not change). A file that cannot be read is no such failure (v0.10, §5.6). Recorded so it is reviewable; revisit with WP-3.5 fuzz data. | WP-3.8 / WP-3.5 | No |
| Q9 | **OCR sub-priority inside the semantic lane.** This spec fixes only the concurrency cap; SPEC-0007's semantic lane processes files in scheduler order and defines no "below text work" tier. | SPEC-0007 owns lane order and priority; if OCR needs a sub-priority, it is an `IndexJob.priority` value the scheduler computes for the OCR-carrying semantic job — the existing `priority: i32` field, no new field and no lane change — and A-3 records that option. This spec adds no lane or priority rule. | SPEC-0007 owner (WP-3.1/WP-3.2) | No — **Resolved (v0.7)** by SPEC-0007-R46: a priority value alone cannot keep OCR behind text, because the aging floor comes from the persisted trigger, so OCR backfill gets its own `OcrBackfill` trigger (band 5, floor 4). |
| R-a | **O1 may not hold for medium.** Stage A's contended per-page times were 1.34 s (tiny), 13.7 s (medium), 0.46 s (OS) on 4 threads; those are 2–4× a quiet host per the report, which still leaves medium plausibly above 2.0 s. | O1 is measured in Stage B and reported honestly. A medium-size default that misses O1 cannot be the CPU default, which is an argument for tiny first (Q1). | WP-3.8 | No |
| R-b | **O4's no-text slice is too small.** Four blank pages cannot resolve a 1 % threshold (the smallest non-zero share is 25 %). | WP-3.8 expands the no-text and degraded-scan slice (methodology §8.8) before O4b is marked Verified; Stage A's 0/4 is screening evidence only. | WP-3.8 | No |
| R-c | **Retrieval impact is a proxy.** Stage A's nDCG is an anchored-phrase BM25 proxy, saturated at 1.0 for every CPU finalist; it ranks nothing. | WP-3.8 recomputes retrieval impact with `seeky-eval` on the judged scanned-document slice once WP-3.4 creates it; no retrieval claim in this spec rests on the proxy. | WP-3.8 + WP-3.4 | No |
| R-d | **Hallucination on real scans.** The Stage A slice is clean rendered prose; partial pages, photos, and bleed-through stress O4 far more, and Florence-2 base already failed the blank-page criterion. | The selected engine must pass O4a and O4b on the expanded slices before the ADR, and the transcription rule's repetition guard (SPEC-0005-R15) stays mandatory. The engine never "repairs" a page. | WP-3.8 | No |
| R-e | **The OS component's privacy is an OS contract.** `Windows.Media.Ocr` is local by design, but Seeky cannot prove the OS does not phone home. | Use only the documented local API, record the OS build in the report, and state the dependency in the third-party notices; if the maintainer is not satisfied, the ORT family is the default and the OS component is dropped (Q4). | WP-3.8 + maintainer | No |
| R-f | **SPEC-0008 acceptance.** R13, R14, R19, and R21 build on its candidate threshold, provenance value, and `ImageOnly` row; SPEC-0008 is **Accepted v0.3**, so that dependency holds. | If a later SPEC-0008 revision changes those rows, this spec's matching rows are revised in the same change. The remaining implementation gate is A-1–A-5, not a spec acceptance. | Orchestrator / SPEC-0008 owner | No (satisfied) |

### 7.1 Required cross-spec amendments (before WP-3.8's first commit)

Each amendment is owned by the named spec; this Draft fixes only the contract
it needs and does not edit the other document. An amendment that contradicts a
requirement there blocks WP-3.8, never this review. State of the targets today:
SPEC-0005 is Implemented v1.0 (A-1 is a v1.1 revision); SPEC-0006 is
**Accepted v0.3** (A-2 is v0.4, schema step 4); SPEC-0007 is **Accepted v0.5**
(A-3 is v0.5); SPEC-0008 is **Accepted v0.3** (A-5 is v0.4); SPEC-0013 is
**Accepted v0.3** (A-4 is v0.4). Each revision carries its own changelog row and,
for an accepted spec, a decision-log entry.

| # | Target | Amendment |
|---|---|---|
| A-1 | SPEC-0005 v1.1 | `OcrEngine` changes: `identity()` → `&OcrCapabilityIdentity` (**required**, and the source of the provenance engine id/revision, R19); `descriptor()` narrowed to `Option<&ActiveModelDescriptor>` (**provided**, default `None`, so the OS component reports no fabricated model identity); `tier()` → `CpuDefault` (default); `supported_languages()` → `&[]` meaning "not declared" (default); `unload()` → no-op (default); `recognize_page_detailed()` → `OcrPageText` (required, no prompt parameter); v1.0's `recognize_page` keeps its signature and becomes a **provided** method returning `recognize_page_detailed(..).text`. New core types: `OcrLine`, `OcrPageText`, `OcrTier`, `OcrCapabilityIdentity`. Changelog row: "v1.1 — `OcrEngine` extended additively for SPEC-0009 (identity, optional model descriptor, tier, supported languages, detailed page result, session release); `recognize_page` becomes a delegating provided method; the OS component reports an identifier and no model descriptor; no sampling or user-prompt API; no existing implementation breaks." |
| A-2 | SPEC-0006 v0.4 (schema step 4) | Add the `ocr_files` and `ocr_pages` tables per §4.3, `user_version` 4, a forward-only migration that adds tables only, no `files` column, no generation/channel/vector; its own test asserts the R6 `SchemaTooNew` refusal on a v2 binary and that existing rows are unchanged. §4.1 records the new tables. |
| A-3 | SPEC-0007 **v0.5** (Accepted-spec amendment) | One field on the existing variant, not a new enum: `IndexerEvent::JobFinished { lane: Lane, outcome: JobOutcome, ocr: Option<OcrJobSummary> }`, with `ocr: None` for every job that ran no OCR step and for the fast/visual lanes, and `JobOutcome` unchanged; `OcrJobSummary` lives in `seeky-core` (§4.4) and its `pages_total` is the candidate count. A `Done` job may carry `Unavailable`. Also add the additive `JobTrigger::CapabilityReady`, used by R14's re-enqueue through the existing enqueue path; and, only if the bake-off shows a need, an OCR sub-priority expressed as the existing `IndexJob.priority` value (no new field, no lane change). Changelog row + decision-log entry. |
| A-4 | SPEC-0013 v0.4 (Accepted-spec amendment) | Represent the OS component **only** as a non-downloadable capability identity in the resolver/config: `OcrCapabilityIdentity::OsComponent { api, revision }`, resolved from a capability probe. Do **not** add an OS/non-redistributed asset variant: SPEC-0013's `AssetClass` and `files[]` stay untouched, the asset manifest lists redistributed assets only (R1), and R25's licence refusal applies to those only; a review-required asset needs its review flag (R6). Changelog row + decision-log entry. |
| A-5 | SPEC-0008 **v0.4** (Accepted-spec amendment) | State the 1.0 decision: an OCR'd document keeps the language recorded for it — `Unknown` when extraction could not identify it — and there is **no** second identification pass over OCR text in 1.0; a re-identification pass is deferred to a later revision. Add the changelog row. R15 implements the "attempt and stay `Unknown`" behaviour meanwhile. |

### 7.2 Conflicts recorded while drafting (ADR-0029)

1. **`OcrEngine`'s shape (Q5, A-1).** SPEC-0005 is Implemented and its
   `recognize_page` returns `String`; SPEC-0008-R23 requires a per-page mean
   confidence that a `String` cannot carry. Higher-precedence document wins
   (SPEC-0008 is the OCR contract; SPEC-0005 is the runtime contract), so this
   spec takes the **additive** path and records the SPEC-0005 v1.1 amendment
   instead of dropping the confidence. No Accepted ADR is contradicted.
2. **Schema ownership (Q6, A-2).** SPEC-0008's comment delegates a schema
   addition to this spec while SPEC-0006 owns the schema. Resolved
   conservatively: the data contract stays here, the DDL and migration move to
   SPEC-0006 v0.4, and no `files` contract changes.
3. **Retrieval-impact evidence (R-c).** The merged WP-2.11 row and the screening
   report call the proxy "screening evidence only"; no requirement here depends
   on it.
4. **OS component vs the asset manifest (R1, A-4).** SPEC-0013's manifest is
   built for redistributed assets (`files[]`, licence, notice, signature); the
   OS component has none of those and must not be given fabricated ones. A-4
   therefore chooses **one** representation — a resolver/config capability
   identity, with `AssetClass` and `files[]` untouched — and rules out the
   asset-variant alternative, so no future implementer can read the two
   documents as permitting both.

### 7.3 Review findings and where v0.2/v0.3 fix them

| Finding | Correction |
|---|---|
| B1 R10 forbade the transcriber the spec allows | R10 now forbids generative **output and use** (caption, summary, answer, translation, annotation, query text) and permits a transcription model solely through ADR-0021 decision 2's gate as `ModelRole::OcrTranscribe`, with no caller prompt; the inspection and a new unit test check that split |
| B2 zero-file OS component vs SPEC-0013-R1/R6 | R1 now separates a redistributed asset from a non-downloadable **capability identity** (`OcrCapabilityIdentity::OsComponent`), and A-4 gives SPEC-0013 the representation; the zero-file test is replaced |
| B3 R2 assumed a model family for every tier | R2 is scoped to model-backed tiers and states that the OS default loads no graph and opens no session; one family per **tier**, so a GPU pack may be another family (Q3) |
| B4 R21 claimed rollback openability | R21 now says the previous binary refuses the store with SPEC-0006-R6's `SchemaTooNew`, that in-place rollback is not claimed, and that the tables are content-harmless; the `..._reopenable` test is replaced |
| B5 R28/§4.4 cited a nonexistent SPEC-0002 §9 sink and duplicated SPEC-0007 | §4.4 and R28 use `EngineEvents` (SPEC-0002 §4.1) and SPEC-0007's `IndexerEvent`/`JobErrorKind::ImageOnly`; the only addition is an optional `ocr: Option<OcrJobSummary>` on `JobFinished` (A-3), and the `OcrEvent` enum — including the unlisted "queued" event — is removed |
| B6 R22 defined lane priority | R22 keeps only the OCR concurrency cap and the governor modes it consumes; lane order and any sub-priority are SPEC-0007's (Q9, A-3) |
| B7 R6 duplicated the provisioner licence gate | R6 now requires the OCR **metadata** and lets SPEC-0013-R25/R26 refuse; the test is a fake-manifest metadata check plus an inspection, and review-required vs forbidden is stated |
| B8 R19/R21 owned the DDL and migration | §4.3 is a data contract; the DDL, `user_version`, migration, and `SchemaTooNew` test are SPEC-0006 v0.4 (A-2), and R19/R21 reference it; this spec's tests are persistence and re-OCR behaviour |
| B9 the SPEC-0005 amendment was incomplete | §4.1/A-1 now list every member with its default (and B10 added `identity()` plus the `descriptor()` narrowing), `recognize_page` becomes a delegating **provided** method so divergence is type-enforced (R8), and A-1 carries the v1.1 changelog row |
| R7/ADR-0019, R1 wording, Q3 family, R4 citation, R6 dots.ocr, R15 identifier, R18 mapping, R19 provenance split, R24 budget wording, R25/R26 window | All corrected: R7 states that the OS component may be the default and why an OS API is not a second engine; R1 says "two tiers under one `OcrPack` class"; Q3 allows a different family per tier; R4 cites SPEC-0005-R17/ADR-0019 decision 7; R6 distinguishes review-required from forbidden; R15 runs no second identifier (A-5); R18 names the page→file mapping; R19 attributes the hashes to this spec; §1 and §6.2 stop reading as budget claims; O2's measurement window is stated |
| SPEC-0006/0007 accepted during the review | The draft cites the accepted texts (§4.4 v0.4, §4.3 v0.3): OCR is `Lane::Semantic` work on the file's current generation (no fourth lane), `IndexerEvent` and `JobErrorKind::ImageOnly` are the reporting surface, `passages.source = 'ocr'` already exists so only the provenance pair is new, and a recoverable `Unavailable` leaves the index job `Done` while a `Ready` transition re-enqueues the candidates (R14) |
| **B10** `descriptor()` had no OS value | `identity()` is now the required member and the provenance source (`Asset { .. }` / `OsComponent { api, revision }`), `descriptor()` is narrowed to `Option` with a `None` default, the OS adapter returns `None`, and A-1/changelog list both; tests `os_engine_identity_is_os_component_and_descriptor_is_none`, `provenance_identity_comes_from_the_engine_identity` |
| **B11** A-4 offered an option R1 forbids | A-4 now chooses **one** representation — the resolver/config capability identity — and says explicitly that `AssetClass`, `files[]`, and the manifest stay untouched; the asset-variant alternative is ruled out, and R1's "appears in no asset manifest" stands unqualified |
| **B12** A-3 imprecise and one version behind | A-3 targets SPEC-0007 **v0.5** and names the exact change: `IndexerEvent::JobFinished { lane, outcome, ocr: Option<OcrJobSummary> }`, `None` for non-OCR jobs, `JobOutcome` unchanged, `pages_total` = candidate count, `Done` may carry `Unavailable`, plus `JobTrigger::CapabilityReady` and the `IndexJob.priority` option; §4.4 mirrors it |
| **B13** stale SPEC-0007/0008 status | Header note, §2, §4.4, R-f, §7.1 and A-5 now say SPEC-0008 **Accepted v0.3**, SPEC-0007 **Accepted v0.4** (A-3 → v0.5), SPEC-0006 **Accepted v0.3** (A-2 → v0.4), and the SPEC-0008 acceptance is recorded as satisfied |
| **B14** A-5 was an either/or | A-5 is a single 1.0 decision: an OCR'd document keeps its recorded language (`Unknown` when unidentifiable), there is no second identification pass in 1.0, and one is deferred; R15 implements exactly that |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.23 | 2026-12-28 | R32: the first page of a pass, and so each picture, gives way to searches too, and the time limit is described as it works ([ADR-0132](../adr/0132-indexing-waits-a-moment-after-a-search.md), SPEC-0007-R6). 0.20 to 0.22 belong to the plan `2026-12-27-sumoocr-default`, which lands after this. Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation) |
| 0.22 | 2026-12-28 | No requirement changes. [ADR-0130](../adr/0130-cpu-ocr-default-sumoocr-tiny.md) makes SumoOCR tiny in FP32 the CPU default: §1 and Q1 name it, and §6.2 has the values that were measured on T2 (plan `2026-12-27-sumoocr-default`, step S3.4). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-28, ADR-0029; same-model-family limitation) |
| 0.21 | 2026-12-27 | R9: identical text is promised for one provider on one processor, no longer for every platform, which was never true. R35: only lines of one padded width share a batch. Until now a line was padded to the widest one of its batch, so its text could depend on the other lines and on the batch size of the provider (plan `2026-12-27-sumoocr-default`, step S3.5, D7). On 420 test pages the processor and the card now differ on 5 pages instead of 239 with SumoOCR, and on 9 instead of 278 with the current model. `ocr.preprocessing_version` stays, so pages that were read before stay as they are. Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.20 | 2026-12-27 | R20: another OCR model reads, embeds, and writes nothing again; only a record that is missing, changed, unreadable, or of another preprocessing version is read. R19, R31, R33, §5.2, and §5.3 follow ([ADR-0129](../adr/0129-a-new-ocr-model-does-not-read-pages-again.md)). R20 is Open until steps S1.2 to S1.4 of the plan `2026-12-27-sumoocr-default`; steps S1.1 to S1.4 reach `main` together, in one pull request |
| 0.19 | 2026-12-27 | R18: the limit is for one page and not for the file, it follows the mode, PDFium draws in slices, and a panic of a page is contained ([ADR-0128](../adr/0128-a-scanned-page-has-its-own-time-limit.md)). The row was Open while the limit existed only in tests; it is Implemented since steps S2.1-S2.3, which add the tests of the log line and of the reopened document. Step S3.2, before the merge: one long wait counts for at most half of the limit, and a finished page is kept with its form. R36: the limits hold for each page. Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.18 | 2026-12-27 | R18: the longer deadline of the default mode is for the extraction of text only ([ADR-0127](../adr/0127-a-slower-core-gets-more-time-for-a-file.md)). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.17 | 2026-12-27 | R22: at full speed the next page is prepared while the current one is recognized, and the threads follow the plan of the mode. The row is Open: nothing outside tests asked for the higher concurrency ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.16 | 2026-12-27 | R40: a result is stored when the index reaches, during the pass, the version that the pass read. Before, it was refused, and the page was recognized a second time (plan `2026-12-25-search-ranking`, found by the CI of the joined branch) |
| 0.15 | 2026-12-27 | `main` and the plan `2026-12-25-search-ranking` are joined. Both had versions 0.10 and 0.14. R33 says both when a stored page counts and that failed pages are tried once more after an update |
| 0.14 | 2026-12-26 | R17: a TIFF page is refused by the same two numbers as other pictures, and the second buffer of its decoder counts (plan `2026-12-25-search-ranking`, step S10.1, finding C59). |
| 0.13 | 2026-12-26 | [ADR-0113](../adr/0113-a-picture-is-decoded-when-its-memory-fits.md), plan `2026-12-25-search-ranking`: R17 refuses, from the header, a picture above `ocr.max_pixels_per_page` whose decoding for recognition holds more than 200 MB, so that recognition stays within O2 (it changes ADR-0107 decision 2). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation). |
| 0.12 | 2026-12-26 | Plan `2026-12-25-search-ranking`, step S2.16: R39 also names gray pictures with 2 or 4 bits for each pixel. The image library refuses them, and an index of a real desk holds 26 such pages. Status: R39 Implemented. |
| 0.11 | 2026-12-26 | [ADR-0107](../adr/0107-a-page-that-is-too-large-is-made-smaller.md), plan `2026-12-25-search-ranking`, step S2.20: R16 draws a page above the cap at the highest resolution that fits, R17 decodes a picture of up to `ocr.image.max_decoded_pixels` pixels and reduces it, with the same number for the filter before recognition and for the preview; R33 tries failed pages, and a recognition that failed as a whole, again once after an update. New key `ocr.image.max_decoded_pixels` |
| 0.10 | 2026-12-26 | **Every page of a TIFF ([ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1).** Adds R39 (`Open` until step S2.16): a TIFF has pages, and Group 3 and palette pictures are decoded. R17 and R38 point to it. R21: storing recognized text also writes the identity of the file (SPEC-0006-R71) and numbers its passages again (SPEC-0006-R72). R33 names what tells a changed file |
| 0.9 | 2026-12-26 | **Plan `2026-12-25-search-ranking`, step S1.10.** R2 loses its OS-component clause and the test `os_component_tier_loads_no_graph_and_no_session`: no code path has an OS component as the CPU default (ADR-0049 selects PP-OCRv6 tiny). §4.1 says when the requirement comes back. |
| 0.14 | 2026-12-26 | **A changed scan loses its old text (plan `2026-12-26-changed-scans`, steps S1.2 and S1.3).** Adds R40 and R41. A stored page counts only when the active engine read it from this version of the file; every other one is compared or read again, also without an engine. R14, R18, R20, R21, R31 to R34, §4.3, §5.3, and Q8 change with it. Step S1.6, after a review of the code: a renamed scan gets its pass (R31), a page reader that does not load removes nothing (R40), and a store that cannot be read is not an empty one (R19) |
| 0.10 | 2026-12-26 | **A page whose file cannot be read is not a broken page (plan `2026-12-25-spec-promised-tests`, step S2.16).** R13 and §5.6: when another program holds the file of a scan, or its disk goes away, no page gets an outcome, and the job is tried again. Until now each of its pages counted as failed for good. Version 0.9 belongs to plan `2026-12-25-search-ranking` |
| 0.8 | 2026-12-06 | **Plan `2026-12-06-performance-auto-storage-and-bench-hardening` step S1.2 and Wave 4.** Adds R35 (width-bucketed `rec` micro-batches with padding to the bucket width, decoded-text parity against single-crop recognition, and a batch size of 1 as the disable path), R36 (one PDFium document handle per OCR job across pages), and R37 (`seeky-bench ocr --backend cpu\|webgpu\|auto` with separated `raster_ms`, `det_ms`, and `rec_ms`). Additive and `Open`; R1-R34 are unchanged, including R9's determinism rule and R18's extraction deadline and memory bound. |
| 0.3 | 2026-11-29 | **Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029)** after the third delegated review ([PR #48](https://github.com/bgeneto/seeky/pull/48), [approval](https://github.com/bgeneto/seeky/pull/48#issuecomment-7252288693)); no requirement text changed at acceptance, version stays 0.3, 29/29 §6.1 coverage. |
| 0.3 | 2026-11-29 | Revision after the second delegated review (B10–B14, §7.3): `OcrEngine` gains a required `identity()` and narrows `descriptor()` to `Option` with a `None` default, so the OS component reports `OsComponent { api, revision }` and no fabricated model facts (R7, R19, §4.1, A-1); A-4 chooses the resolver/config capability identity and rules out the asset-variant alternative; A-3 targets SPEC-0007 v0.5 with the exact `JobFinished { lane, outcome, ocr }` field, the `JobTrigger::CapabilityReady` re-enqueue path, and the `IndexJob.priority` sub-priority option; R15 states the empty-language-set rule and the "stays `Unknown`" decision; A-5 is now that single 1.0 decision; and every SPEC-0006/0007/0008 status reference is updated to Accepted v0.3/v0.4/v0.3. Still **Draft**. |
| 0.2 | 2026-11-29 | Revision after the first delegated review (PR #48, B1–B9 and the non-blocking corrections, §7.3): R10 distinguishes forbidden generative output from the ADR-0021-gated transcriber; R1/R2 model the OS component as a non-downloadable capability identity and scope the one-family rule to model-backed tiers and per tier; R21 drops the rollback-openability claim under SPEC-0006-R6; R28/§4.4 ride `EngineEvents`/`IndexerEvent` with no second event enum and no "queued" event; R22 keeps only the concurrency cap (lane priority is SPEC-0007's, Q9); R6 states metadata and defers refusal to SPEC-0013-R25; §4.3 keeps only the data contract and A-2 moves the DDL/migration to SPEC-0006 v0.4 (schema step 4); §4.1/A-1 list the `OcrEngine` additions with defaults and the SPEC-0005 v1.1 changelog. R14 adds that a recoverable `Unavailable` never skips the index job and that a capability transition to `Ready` re-enqueues the candidates. Adds §7.1 (A-1–A-5) and R-f. Rebased on the accepted SPEC-0006/SPEC-0007 v0.3. Still **Draft**. |
| 0.1 | 2026-11-29 | Initial draft (Lane P14): two OCR tiers and their licence/identity gate (R1–R6); the `OcrEngine` slot completed with per-page detail and no prompt (R7–R10); candidate selection, typed outcomes, `ImageOnly`, and unsupported languages (R11–R15); candidate-only PDF rasterization and bounded image decoding (R16–R18); per-page provenance with raster/text hashes and the selective re-OCR rule (R19–R20); an additive persistence rule (R21); OCR concurrency, governor, cancellation, unload, failure isolation, reporting, and privacy (R22–R29). Grounded in the merged WP-2.11 Stage A report, SPEC-0008 R23/R24, and SPEC-0007's governor modes; no default selected (Q1–Q3). Status: **Draft**. |

| 0.7 | 2026-12-04 | Status only (plan steps S4.1-S4.4, S3.5): R32–R34 Implemented. `ocr.max_pass_ms` bounds a pass (clamped 1,000–120,000 ms, at least one page); a resumed pass folds committed pages without rasterizing them; a pause or the speed-test guard commits the finished pages as a counted partial, and the pass yields to a query between pages. The S4.5 bench report confirms the provisional values. No requirement text changed. |
| 0.7 | 2026-12-04 | Status only (plan step S2.3): R31 Implemented — `reocr_candidates` skips files already pending in the active generation and the re-enqueue uses `OcrBackfill`; both named tests exist. No requirement text changed. |
| 0.7 | 2026-12-04 | **Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029)**, plan step S1.7 ([review-2](../plans/2026-12-04-indexing-ocr-and-provider-speed/review-2.md)). Fixed at acceptance: R32 counts the page cap in attempted pages, as the code does, not transcribed pages, and says a pass attempts at least one page. R31–R34 stay Open. |
| 0.7 | 2026-12-04 | **Proposed amendment** (plan `2026-12-04-indexing-ocr-and-provider-speed`, step S1.5; with ADR-0060). Adds R31 (the capability-ready re-enqueue skips files already pending and uses SPEC-0007-R46's `OcrBackfill`; supersedes R14's `CapabilityReady` clause), R32 (`ocr.max_pass_ms` wall-clock pass budget, at least one page, the page cap as a ceiling, a counted partial, query yield), R33 (resume cursor: a resumed pass never rasterizes a committed page), and R34 (a pause or the speed-test guard commits the finished pages; supersedes R25's pause clause). §4.5 corrects the page-cap key to `ocr.max_pages_per_pass`, the key the code reads, and adds `ocr.max_pass_ms`; §5.2 notes the change; §7 Q9 is resolved by SPEC-0007-R46. Accepted in S1.7 (row above); the §4.5 key-name correction was in force from S1.5. |
| 0.6 | 2026-12-03 | **ADR-0058 accepted (D-0213).** Adds R30: the OCR page cap is per pass (`max_ocr_pages_per_pass`, 500), excludes pages with valid provenance, commits `PartialOcred` and resumes, and becomes `Ocred` only when every candidate page is committed. §5.2 records the rule; R30 remains Open until the OCR-pass phase. No existing requirement changed. |
| 0.5 | 2026-11-30 | [ADR-0049](../adr/0049-cpu-ocr-default-ppocrv6-tiny.md) resolves §7 Q1-Q3 (maintainer decision): PP-OCRv6 tiny is the provisional CPU default, `ocr.enabled` defaults to `true`, and 1.0 ships no GPU pack. No requirement changed |
| 0.4 | 2026-11-29 | Aligns the landed amendments: SPEC-0006's OCR tables are schema **step 4** (`user_version` 4) because WP-3.1's job-key migration already owns v3; SPEC-0007 is v0.5 and SPEC-0013 v0.4. No requirement text changed. |
