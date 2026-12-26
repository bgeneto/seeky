# Specifications

Specs are the behavioral contracts of the built system: EARS requirements
with stable IDs, the tests that prove them, and their benchmark gates.
Since [ADR-0059](../adr/0059-plan-driven-change-process.md), changes start
from an approved **plan** in [`../plans/`](../plans/README.md), not from a
new spec. A plan that changes specified behavior amends the spec (requirement,
§6.1 test names, version, changelog), reviewed like an ADR; a new spec is
written only for a new subsystem or a new public contract that has none.
[`tools/spec-tests`](../../tools/spec-tests/README.md) checks in CI that every
test named by an Implemented requirement exists.

## Lifecycle

```text
Draft ──► Review ──► Accepted ──► Implemented ──► Verified
  │                     │
  └──► Rejected         └──► Superseded (by SPEC-XXXX)
```

| Status | Meaning | Who moves it |
|---|---|---|
| Draft | Being written; may be incomplete | Spec author (human or agent) |
| Review | Complete; open for comments | Spec author |
| Accepted | Binding contract; implementation may start | Maintainer, or a delegated acceptance reviewer (ADR-0029) |
| Implemented | Code merged for every requirement; acceptance tests pass | Implementer |
| Verified | Benchmark gates passed on reference hardware; report linked | Benchmark runner, with the report linked |
| Superseded / Rejected | Kept for history | Maintainer, or a delegated acceptance reviewer (ADR-0029) |

Rules:

1. One spec per file: `SPEC-NNNN-<slug>.md`, numbered in order, never reused.
2. A spec may refine, never contradict, [`../product/vision.md`](../product/vision.md),
   Accepted ADRs, and [`../architecture/`](../architecture/README.md). If it must,
   write an ADR first.
3. Requirements use **EARS** syntax and carry stable IDs (`SPEC-0007-R12`) that
   tests and PRs reference.
4. Every requirement is verifiable: by a test, a benchmark gate, or an
   inspection step named in the spec.
5. Changing an Accepted spec: edit with a changelog entry at the bottom that
   names the plan making the change; if the
   change alters behavior already implemented, bump the spec version and list
   the migration.
6. Progress is tracked per requirement in the spec's §3 **Status** column
   (`Open` → `Implemented` → `Verified`), updated by the commit that implements
   or verifies the requirement. A spec delivered over several plans or steps
   stays **Accepted** while any requirement is `Open`; the index then shows
   progress, for example `Accepted (4/11 implemented)`. A versioned spec names
   the version: `Implemented (v1); v2 Accepted`.
7. The [index](#index) status always matches the spec header; change both in
   the same commit.

## EARS cheat sheet

| Pattern | Template |
|---|---|
| Ubiquitous | The `<system>` shall `<response>`. |
| Event-driven | When `<trigger>`, the `<system>` shall `<response>`. |
| State-driven | While `<state>`, the `<system>` shall `<response>`. |
| Unwanted behavior | If `<condition>`, then the `<system>` shall `<response>`. |
| Optional feature | Where `<feature is present>`, the `<system>` shall `<response>`. |

Example: *When a watched file is renamed and its content is unchanged, the
engine shall update its path without computing any new embedding.*
(verified by an integration test and gate I5).

## Index

Status follows the lifecycle above. The **Phase** and **Work packages**
columns are historical: they refer to the closed
[work-package plan](../archive/plans/seeky-implementation-plan.md); new
amendments name the plan that made them in the spec's changelog.

| Spec | Title | Phase | Work packages | Status |
|---|---|---|---|---|
| [SPEC-0001](SPEC-0001-workspace-and-crate-boundaries.md) | Workspace and crate boundaries | 0 | WP-0.1 | Implemented (v0.10) |
| [SPEC-0002](SPEC-0002-engine-api.md) | Engine API (v1 headless; v1.1 evaluation extension; v2 progressive search; v2.1 terminal-failure transport) | 0, 4 | WP-0.2, WP-0.3, WP-4.3; v1.1 gates WP-1.2/WP-1.6 | Implemented (v1, v1.1); v2 and v2.1 Accepted (delegated: llm:deepseek-flash@2026-11-29/30, ADR-0029); §11 search history Accepted (delegated: llm:grok@2026-11-30, 2026-11-30, ADR-0029; v0.14 R53 deduplication per ADR-0080, maintainer directive 2026-12-07, plan `2026-12-07-search-history-dedup`); v0.13 §12 API v2.2 `Refined` handoff (R61–R62) Implemented (plan `2026-12-06-performance-auto-storage-and-bench-hardening`); v0.15 §13 preview rendering and highlights (R63–R66, ADR-0084, plan `2026-12-06-preview-rendering-and-highlights`) Implemented; v0.16 §13 Markdown/HTML preview (R64 amendment, R67, ADR-0088, plan `2026-12-08-markdown-and-html-preview`) Implemented; v0.17 R67 amendment (local CSS/raster inlining, typographic fallback, `external_resources_blocked`, plan `2026-12-08-html-preview-local-assets-and-notice`) Implemented; v0.18 §13 structured Office/ODF preview (R64 amendment, R68, ADR-0089, plan `2026-12-08-structured-office-and-odf-preview`) Implemented; v0.20 one search (R69) and named derived sets (R70), amends R3, R4, R17, R25, R41 (ADR-0105, plan `2026-12-25-search-ranking`) Implemented |
| [SPEC-0003](SPEC-0003-evaluation-harness.md) | Evaluation and benchmark harness | 1 | WP-1.1, WP-1.2, WP-1.5, WP-1.6, WP-1.8, WP-4.12 (R33) | Accepted (maintainer pre-approval in /goal; R33 per ADR-0036) (49/49 implemented); v0.6 R35–R39 Implemented (truthful `perf` stages, `--query-cache`, per-stage telemetry, complete `measured_auto`, per-role routing record; plan `2026-12-06-performance-auto-storage-and-bench-hardening`); v0.8 adds R40 (dates of the files of a corpus); v0.9 to v0.20 add R41–R49 (one pipeline, records that name what they measured, distinct questions, `desk-check`, `blind`; ADR-0105, plan `2026-12-25-search-ranking`): Implemented |
| [SPEC-0004](SPEC-0004-sdc-corpus-and-judgments.md) | Seeky Desktop Corpus and relevance judgments (incl. the visual slice) | 1, 10 | WP-1.3, WP-1.4, WP-10.1 | Accepted (maintainer pre-approval in /goal; amended to 0.28) (30/32 implemented; v0.10 to v0.27 add R28–R32, the corpus `sdc-desk` and its questions, ADR-0105, ADR-0114, plan `2026-12-25-search-ranking`: R28–R30 Implemented, R31 and R32 open) |
| [SPEC-0005](SPEC-0005-model-manifest-and-ort-adapter.md) | Model manifest (incl. modalities and components), ONNX Runtime adapter, and bake-off toolchain | 1.6 | WP-2.1, WP-2.2, WP-2.13 | Implemented (WP-2.1, WP-2.2, WP-2.13; gates not Verified); v1.3 R31 (releasable, lazily rebuilt indexing session, ADR-0064) Accepted (delegated: llm:deepseek-v4.1-flash-fast@revision-unavailable, 2026-12-05, ADR-0029; same-model-family limitation), Implemented; v1.5 R32–R34 Implemented (fail-open run-time arena shrink, write-once optimizer output, lazy rebuild keeps the accelerator policy; plan `2026-12-06-performance-auto-storage-and-bench-hardening`); v1.6 amends R19 (the hybrid golden test runs the default model) |
| [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) | Storage, index backends, index generations, and embedding channels | 0.27 | WP-2.4, WP-2.5, WP-2.13, WP-3.7 | Implemented (v0.27 amends R23, R30, and R44 (a derived set names its rules, ADR-0105); v0.26 amends R44 (common words, ADR-0104); v0.25 adds R70 (excluded subfolders of a root, ADR-0101); v0.23 adds R66-R69 (bounded full-text merge, ADR-0098, and bounded exit, ADR-0099); v0.22 adds R63-R65 and amends R60-R61 (status rows kept by the writer, schema v15, ADR-0097, Implemented); v0.21 adds R61-R62 (deferred store checks, ADR-0096, Implemented; accepted by maintainer direction, 2026-12-23); v0.20 adds R60 (idle clean-shutdown stamp and verified quick_check skip, ADR-0095); v0.19 amends R44 (validated persisted high-DF memo + asynchronous warm, ADR-0095); v0.18 adds R59 (schema v14 recipe stamps, ADR-0091, Implemented); 43/43 active requirements; R4/R5 retired; schema v11 for ADR-0066/0067; R44/R45 for ADR-0070); v0.13 R46–R55 Implemented (snapshot-cache invalidation, tiered compaction, pooled applier reader, probe config, one-statement vacuum, re-armed idle vacuum, single-count totals, clean pre-v11 recreation, orphan paths, bounded passage-context hydration; plan `2026-12-06-performance-auto-storage-and-bench-hardening`); v0.14 R45 amended: filename matching folds Unicode case and diacritics; v0.15–v0.16 R57 (scored filename mode + single-digit terms) Implemented and R23 scoped to substring mode (ADR-0083, ADR-0086); v0.17 R58 (schema v13 `lossy_replacements` + async `encoding_backfill_v1`, ADR-0087) Implemented (57/57 implemented) |
| [SPEC-0007](SPEC-0007-indexing-pipeline.md) | Indexing pipeline: jobs, two-speed lanes, cache, reconcile, governor | 0.30 | WP-3.1, WP-3.2, WP-3.3, WP-3.6, WP-3.10 | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029); v0.30 amends R68 (a busy graphics card, ADR-0103); v0.29 adds R72 (idle lanes sleep, ADR-0102); v0.28 adds R69-R71 (user exclusions, ADR-0101); v0.26 amends R38 and adds R65-R67 (bounded merge and exit, ADR-0098, ADR-0099); v0.25 amends R14 (coverage is read from status rows, ADR-0097); v0.24 adds R64 (lanes wait for the store's page check, ADR-0096, Implemented; accepted by maintainer direction, 2026-12-23) (54/55 active requirements implemented; R34 open; R47 retired; R51–R54 implemented); v0.18 adds R53 (OCR cursor without `file_contents`) and R54 (idle incremental vacuum) with ADR-0066; v0.14 R50 (memory-pressure relief, ADR-0064); v0.13 R46–R49 (OCR backfill, ready window, lane activity); v0.20 R56–R59 Implemented (`Paused`→`Default` indexing-session rebuild, `OcrLane` release drops the engine, ceiling-bound OCR pass, 120 s idle reranker eviction; plan `2026-12-06-performance-auto-storage-and-bench-hardening`) |
| [SPEC-0008](SPEC-0008-document-extraction.md) | Document extraction, language ID, and chunking | 0.25 | WP-3.4, WP-3.5, WP-3.9, WP-3.10 | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029) (34/36 implemented; R8 and R12 open); v0.25 opens R8 again (the name of a file without text does not find it; plan `2026-12-25-search-ranking`, step S2.3); v0.24 makes the class switches answer before their sweep (R6, R33); v0.23 adds R36 extraction recipe versions (ADR-0091, Implemented); v0.22 adds R35 short-document floor (ADR-0090, Implemented); v0.21 adds ODS/ODP extraction (plan `2026-12-08-ods-and-odp-extraction`); v0.20 amends R7 and adds R34 layered text encoding detection (ADR-0087, Implemented); v0.19 adds MHTML/MHTM; v0.16–v0.17 adds structured 5-family code extraction, expanded opt-in `Code` extensions, and R31 code semantic distillation (ADR-0075); v0.15 keeps the PoC `1200/200` window deployed until the bake-off and smoke gate (ADR-0069) while `structure-384-48` remains selectable; v0.14 selected the target and persists the heading path (ADR-0068); v0.13 moves R29's per-reason health breakdown into Settings › Advanced diagnostics (D-0220) |
| [SPEC-0009](SPEC-0009-ocr-asset-pack.md) | OCR asset pack (CPU default tier, optional GPU pack) | 0.9 | WP-2.11, WP-3.8 | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029); v0.6 adds implemented R30 (ADR-0058); v0.7 R31–R34 (ADR-0060: idempotent re-enqueue, wall-clock pass budget, resume cursor, pause as a counted partial) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029), Implemented; v0.8 R35–R37 Implemented (width-bucketed `rec` batches with parity, one PDFium parse per OCR job, `seeky-bench ocr --backend` with separated stage timings; plan `2026-12-06-performance-auto-storage-and-bench-hardening`); v0.9 removes the clause of R2 about an OS component as the CPU default (plan `2026-12-25-search-ranking`) |
| [SPEC-0010](SPEC-0010-ranking-pipeline.md) | Ranking pipeline: query analysis to diversity | 0.13 | WP-4.1, WP-4.2, WP-4.4-WP-4.9 | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029; v0.4 maintainer direction, 2026-12-01, ADR-0055; v0.5 maintainer directive, 2026-12-05, ADR-0070) (63/63 implemented); v0.6 R64–R68 single-pass hydration, parallel retrieval, rerank scheduling, and snippet reuse Implemented (plan `2026-12-06-performance-auto-storage-and-bench-hardening`); v0.7 R70 (identifier clause modes + short-identifier phrase) Implemented, R15/R42 clarified (ADR-0083) (70/70 implemented); v0.11 amends R1, R4, R42, R58, R70 (one search, ADR-0105, plan `2026-12-25-search-ranking`) Implemented |
| [SPEC-0011](SPEC-0011-snippet-engine.md) | Snippet engine | 4 | WP-4.10 | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029) (29/33 implemented) |
| [SPEC-0012](SPEC-0012-execution-providers-and-npu.md) | Execution providers and NPU acceleration | 0.19 | WP-5.1–WP-5.13 | Accepted (v0.7 R46 threshold by ADR-0057, maintainer 2026-12-01; v0.6 maintainer direction, 2026-11-30, ADR-0029; v0.5 CUDA revision superseded; v0.4 delegated: llm:deepseek-flash@2026-11-29) (23/39 active implemented; R23–R24 and R31–R38 superseded; R39–R46 WebGPU); v0.9 scoped diagnostics and speed test (R47–R51) Accepted (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029); WP-5.12 R47–R51 Implemented; v0.10 R52–R54 Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-03, ADR-0029); v0.11 R55–R60 (ADR-0061: component workloads, paused selection, speed-test harness, tie rule, probes, lane guard) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029), Implemented; v0.12 R61–R62 provider routing Implemented; v0.13 follows ADR-0064 for R25's R3 value (1.75 GB), no behavior change; R49 superseded by R55; v0.15 R62 adapter identity Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029), Implemented; v0.16 Windows adapter selection approved in ADR-0093; v0.17 cross-platform adapter selection (ADR-0094) |
| [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) | Provisioning and distribution | 0.12 | WP-6.1-WP-6.5, WP-6.8 | Accepted (v0.11 amends R19 (`counting`, ADR-0097); v0.10 adds R46-R47 (ADR-0073), Implemented; v0.9 maintainer revision for D1/ADR-0062; v0.8 maintainer direction, 2026-11-30, ADR-0029; v0.7 CUDA revision superseded; v0.6 delegated: llm:deepseek-flash@2026-11-29) (36/39 active implemented; R33-R38 superseded; R28, R31, R32 open) |
| [SPEC-0014](SPEC-0014-desktop-experience.md) | Desktop experience: shell, i18n, themes, progressive UI | 0.44 | WP-7.1-WP-7.10, WP-7.12-WP-7.14, WP-5.12 desktop half (v1: WP-7.1, WP-7.2; v2: WP-7.3-WP-7.9; v0.6: WP-7.10 search history; v0.7: WP-7.12 WebGPU; v0.10: WP-7.13 file-type badge and OS icons; v0.11: WP-7.14 readable provider diagnostics) | Implemented (v0.44 amends R101 (the status bar says "Semantic indexing"); v0.43 amends R128 (confirmation before a subfolder is no longer ignored); v0.42 amends R82 (the notice after choosing WebGPU); v0.41 amends R112 and others (one Settings page per subject); v0.40 adds R130 (the CPU replaces a busy card, ADR-0103); v0.39 adds R128-R129 (user exclusions, ADR-0101); v0.38 amends R32, R36 and R101 ("counting" coverage state, ADR-0097); v0.37 image text confirmation accepted by maintainer direction, 2026-12-23; v0.36 amends R31 and adds R126 (folder loading, switch saving state) and R127 (index check and damage copy); v0.35 adds R125 (startup gate: first paint before the engine, localized failure, ADR-0095); v1, WP-7.3 R18-R26/R28-R30; WP-7.5 R37-R41; WP-7.6 R42-R44/R47/R48; WP-7.7 R49-R52; WP-7.9 R57-R60; R27); v2 and v0.7 WebGPU Accepted (v0.7 maintainer direction, 2026-11-30, ADR-0029); v0.6 search history Accepted (delegated: llm:grok@2026-11-30, 2026-11-30, ADR-0029); v0.10 file-type badge and OS icons Accepted (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029); WP-7.13 R87–R92 Implemented; v0.11 readable provider diagnostics (R93–R97) Accepted (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029); WP-7.14 R93–R97 Implemented; v0.12 scoped refusals (R98–R100) Accepted (delegated: llm:claude-opus-5-5@2026-12-02, 2026-12-02, ADR-0029); WP-5.12 R98–R100 Implemented; v0.13 R32 unindexed-root state Accepted (maintainer direction, 2026-12-03, ADR-0029, D-0205); v0.14 R35 Full speed toggle Accepted (maintainer direction, 2026-12-03, ADR-0029, D-0211); v0.15 R32/R36 coverage percentage and not-indexed health Accepted (maintainer direction, 2026-12-03, ADR-0029, D-0217); v0.16 R35 Cancel indexing placement Accepted (maintainer direction, 2026-12-03, ADR-0029, D-0218); v0.17 R36 index-health reasons in advanced diagnostics Accepted (maintainer direction, 2026-12-04, ADR-0029, D-0220); R65–R71 superseded; v0.18 status bar and lane activity (R101–R102) Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029), Implemented; v0.22 global shortcut and autostart (R108–R111, ADR-0076) Accepted (maintainer directive, 2026-12-06), Implemented; v0.23 search history deduplication (R74, ADR-0080) Accepted (maintainer directive, 2026-12-07), Implemented; v0.24 Settings destinations (R112) Accepted (maintainer direction, 2026-12-07), Implemented; v0.25 desktop search limit (R113, ADR-0082) Implemented; v0.26 preview rendering and highlights (R114–R119, ADR-0084) Implemented; v0.27 Markdown and HTML visual preview (R114/R117/R119 amendments, R120–R122, ADR-0088) Implemented; v0.28 R121 amendment (HTML external-resources notice with Open action, plan `2026-12-08-html-preview-local-assets-and-notice`) Implemented; v0.29 structured Office/ODF preview (R114/R117/R119 amendments, R123, ADR-0089, plan `2026-12-08-structured-office-and-odf-preview`) Implemented; v0.31 R103–R104 adapter labels Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029), Implemented; v0.32 Windows adapter selection approved in ADR-0093; v0.33 R35 indexing Cancel removal accepted and implemented; v0.34 cross-platform GPU device preference (ADR-0094) |
| [SPEC-0015](SPEC-0015-release-packaging-and-signing.md) | Release, packaging, and signing | 9 | WP-9.1, WP-9.2 | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029); v0.6 installer budget/Linux minimum (ADR-0062/ADR-0063); v0.7 Windows+Linux tag release (ADR-0072); v0.8 site trigger and manual release path (ADR-0074); R33/R34 implemented (v0.7.2) |
| SPEC-0016 | Visual retrieval pack: visual units, channels, fusion, image queries ([ADR-0023](../adr/0023-multimodal-ready-engine.md)) | 10 | WP-10.3–WP-10.7 | Not written |
| [SPEC-0017](SPEC-0017-local-diagnostics-and-logging.md) | Local diagnostics: logs, startup record, crash capture | 0.6 | WP-8.6 | Accepted (maintainer direction, 2026-12-03, ADR-0029; v0.2) (15/16 implemented). v0.6 amends R10 (counting, ADR-0097); v0.4 locates the log actions in Settings › Diagnostics |

Template: [`_template.md`](_template.md).
