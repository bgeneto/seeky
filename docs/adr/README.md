# Architecture Decision Records

One decision per file, numbered, never renumbered. ADRs record **why** the
architecture is the way it is. Accepted ADRs are immutable: to change a
decision, write a new ADR that supersedes the old one and update only the old
ADR's status line.

| Status | Meaning |
|---|---|
| Proposed | Under discussion; must not be implemented yet |
| Accepted | Binding for code, specs, and plans; set by the maintainer or a delegated acceptance reviewer (ADR-0029) |
| Superseded | Replaced; kept for history (see the superseding ADR) |
| Deprecated | No longer relevant; nothing replaces it |

Every benchmark-selected component (embedding model, reranker, lexical engine,
vector store, OCR engine, extractor, …) gets its own ADR that cites the
benchmark report in [`../benchmarks/results/`](../benchmarks/results/README.md)
that justified it.

Template: [`_template.md`](_template.md).

## Index

| ADR | Title | Status |
|---|---|---|
| [0001](0001-tauri-rust-react-shell.md) | Tauri 2 shell, Rust backend, React/TypeScript UI | Accepted (amended by 0015) |
| [0002](0002-sqlite-fts5-only-storage.md) | SQLite + FTS5 as the only storage engine | Superseded by 0020 |
| [0003](0003-hybrid-retrieval-rrf.md) | Hybrid retrieval with filename/path signal and RRF | Accepted (baseline fusion) |
| [0004](0004-gety-artifact-backend-mapping.md) | CPU/CUDA/NPU mapping on Gety model artifacts | Superseded by 0016, 0019 |
| [0005](0005-incremental-watcher.md) | Incremental watcher with per-file indexing | Accepted |
| [0006](0006-narrow-webview-capabilities.md) | Narrow webview capabilities, Rust-side file opening | Accepted |
| [0007](0007-temporary-lfs-model-asset.md) | Temporary Git LFS model asset during the PoC | Deprecated (WP-6.4) |
| [0008](0008-no-sidecar-no-http-api.md) | No sidecar service or HTTP API | Accepted |
| [0009](0009-mit-license.md) | MIT license for Seeky source | Accepted |
| [0010](0010-no-account-no-license-key.md) | No account, activation, or license key | Accepted |
| [0011](0011-slim-first-run-provisioning.md) | Slim first-run provisioning from Cloudflare R2 | Superseded by 0042 (amended by 0018) |
| [0012](0012-two-themes-minimal-ui-en-pt.md) | Two themes, minimal UI, English/Portuguese UI | Accepted |
| [0013](0013-hierarchical-multilingual-retrieval.md) | SOTA multilingual hierarchical retrieval | Accepted |
| [0014](0014-multilingual-model-backend-policy.md) | Multilingual model and backend policy | Superseded by 0016, 0019 |
| [0015](0015-engine-first-architecture.md) | Engine-first architecture: UI-independent Rust engine | Accepted |
| [0016](0016-cpu-first-npu-ready-execution.md) | CPU-first, NPU-ready, GPU-optional execution | Accepted (amended by 0025, 0053; decision 3 by 0073) |
| [0017](0017-spec-and-benchmark-driven-development.md) | Spec-Driven + Benchmark-Driven Development | Accepted (decision 1 superseded by 0059) |
| [0018](0018-lexical-first-availability.md) | Lexical-first availability before model provisioning | Accepted |
| [0019](0019-single-inference-engine.md) | ONNX Runtime as the single inference engine, with a validation gate | Accepted |
| [0020](0020-pluggable-index-backends.md) | Pluggable lexical/vector index backends; SQLite as metadata source of truth | Accepted |
| [0021](0021-no-generative-models-in-product.md) | No generative models in the shipped product | Accepted (amended by 0026, 0028) |
| [0022](0022-permissive-license-gate.md) | Permissive-license gate for code, models, and data | Accepted (amended by 0053) |
| [0023](0023-multimodal-ready-engine.md) | Multimodal-ready engine; visual retrieval as an optional, gated pack | Accepted |
| [0024](0024-source-code-indexing-opt-in.md) | Source-code indexing is opt-in; source files are never opened directly | Accepted |
| [0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md) | Automatic provider selection, opt-in GPU quality tier, and full-speed indexing (amends 0016) | Accepted (amended by 0053; decision 1 refined by 0061; item 5 amended by 0073) |
| [0026](0026-model-verified-evaluation-judgments.md) | Model-verified evaluation judgments (amends 0021) | Accepted (amended by 0028) |
| [0027](0027-progressive-reranking-budget.md) | Progressive reranking with its own latency budget | Accepted |
| [0028](0028-hosted-drafting-for-synthetic-corpora.md) | Hosted-model drafting of evaluation data for synthetic corpora (amends 0021, 0026) | Accepted |
| [0029](0029-autonomous-agent-operation.md) | Autonomous agent operation: delegated maintainer gates (amends 0017) | Accepted (decisions 3 and 6 superseded by 0059) |
| [0030](0030-lexical-engine-and-analyzer.md) | Lexical engine and analyzer default | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029) — confirmed for 1.0 on dev by [0048](0048-1-0-default-stack-confirmed-on-dev.md) |
| [0031](0031-filename-index.md) | Filename/path match index default | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029) — confirmed for 1.0 on dev by [0048](0048-1-0-default-stack-confirmed-on-dev.md); decision 2 for the progressive default superseded by [0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md) |
| [0032](0032-release-builds-unwind-for-extraction-isolation.md) | Release builds unwind so extraction panics stay contained | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029) |
| [0033](0033-chunking-recipe-and-context-header.md) | Chunking recipe and the context header | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029) — decisions 1–2 superseded by [0068](0068-structure-aware-chunking-default.md); the budget-conformance fix and measurement record remain binding |
| [0034](0034-dense-vector-index-and-quantization.md) | Dense-vector index backend and quantization | Superseded by [0067](0067-mmap-int8-flat-vector-backend.md) (vector backend and quantization default; the exact-f32 control remains behind the off-by-default `vector-challenger` feature) |
| [0035](0035-fusion-default.md) | Fusion default after the WP-4.7 bake-off | Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029) — confirmed for 1.0 on dev by [0048](0048-1-0-default-stack-confirmed-on-dev.md); the identifier-emphasis candidate remains unselected |
| [0036](0036-q4-gate-counts-collapsible-duplicates.md) | Gate Q4 counts only collapsible duplicates and family recall | Accepted (maintainer decision, 2026-11-29) |
| [0037](0037-d2-default-download-350-mb.md) | Default first-run download budget D2 is 350 MB | Accepted (maintainer decision, 2026-11-29; amended by 0049) |
| [0038](0038-release-1-0-cpu-only-npu-deferred.md) | Release 1.0 ships CPU-only; NPU acceleration is deferred | Accepted (maintainer decision, 2026-11-29; amended by 0053) |
| [0039](0039-config-snapshot-v2-rebaseline.md) | The v2 config-snapshot schema re-baselines the WP-1.8 smoke gate | Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029) |
| [0040](0040-locked-budgets-v1.md) | Locked budgets v1 (S/I/R/D; O/V provisional) | Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029) |
| [0041](0041-checkout-independent-order-and-identity.md) | Checkout-independent deterministic order and document identity | Proposed |
| [0042](0042-pinned-asset-manifest-on-github-releases.md) | Pinned asset manifest, assets on GitHub Releases | Accepted (maintainer decision, 2026-11-30; amended by 0053) |
| [0043](0043-default-text-embedding-model.md) | Default text embedding model (provisional) | Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029) — confirmed for 1.0 on dev by [0048](0048-1-0-default-stack-confirmed-on-dev.md) |
| [0044](0044-structured-extraction-default.md) | Structured extraction is the engine's default | Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029) |
| [0045](0045-local-search-history.md) | Local search history is a required UI feature | Accepted (maintainer decision, 2026-11-30; decision 4 superseded by [0080](0080-search-history-deduplication.md)) |
| [0046](0046-bm25-parameters-with-the-query.md) | BM25 k1/b travel with the lexical query | Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029); one scorer in place of two since [0109](0109-the-words-of-a-query-are-read-once.md) |
| [0047](0047-release-1-0-decides-on-dev.md) | Release 1.0 decides on `dev`; the SDC `test` split stays sealed | Accepted (maintainer decision, 2026-11-30) |
| [0048](0048-1-0-default-stack-confirmed-on-dev.md) | The 1.0 default retrieval stack is confirmed on dev | Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029) — the dense-vector default is superseded by [0067](0067-mmap-int8-flat-vector-backend.md); the chunking target is [0068](0068-structure-aware-chunking-default.md), with the deployed switch deferred by [0069](0069-defer-structure-chunking-default.md) |
| [0049](0049-cpu-ocr-default-ppocrv6-tiny.md) | CPU OCR default: PP-OCRv6 tiny, on by default (provisional) | Accepted (maintainer decision, 2026-11-30) |
| [0050](0050-opt-in-cuda-acceleration-pack-in-1-0.md) | Release 1.0 offers an opt-in NVIDIA CUDA acceleration pack (amends 0016, 0022, 0025, 0038, 0042) | Superseded by 0053 |
| [0051](0051-progressive-ranking-default.md) | MMR is off in the 1.0 progressive default (supersedes the MMR part of 0048/SPEC-0010; the fusion candidate remains unselected) | Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029); its frozen v1 path ends with [0105](0105-a-measurement-names-what-it-measured-and-expires.md) |
| [0052](0052-network-roots-are-refused.md) | Network (UNC and device) roots are refused | Accepted (maintainer decision, 2026-11-30) |
| [0053](0053-webgpu-replaces-cuda.md) | WebGPU replaces CUDA as the 1.0 GPU acceleration path (supersedes 0050) | Accepted (maintainer direction, 2026-11-30; decision 10 throughput criterion superseded by 0057; decision 7 refined by 0061; decisions 1, 8, 9 amended by 0073) |
| [0054](0054-query-class-weighted-fusion-default.md) | Query-class-weighted RRF (`u0b-cand-b`) as the 1.0 progressive fusion default (supersedes progressive fusion part of 0035/0051) | Accepted (maintainer decision, 2026-12-01; Identifier class row superseded by [0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md); Navigational class row superseded by [0086](0086-filename-digit-terms-and-navigational-rerun.md); its frozen v1 path ends with [0105](0105-a-measurement-names-what-it-measured-and-expires.md)) |
| [0055](0055-strict-boolean-and-phrase-search.md) | Strict Boolean and exact-phrase search (amends SPEC-0010 R14) | Accepted (maintainer decision, 2026-12-01); reads the names of files too since [0106](0106-every-file-can-be-found.md); decision 3 for words without an operator changed by [0109](0109-the-words-of-a-query-are-read-once.md) |
| [0056](0056-indexing-batch-window-default.md) | Indexing batch window default: 128 passages, 32,768 tokens (by the batch sweep) | Accepted (maintainer-directed, 2026-12-01) |
| [0057](0057-webgpu-pack-ships-at-measured-ratio.md) | The WebGPU pack ships in 1.0 at the measured 1.65× indexing ratio (supersedes 0053 decision 10's 2.0× criterion) | Accepted (maintainer decision, 2026-12-01; decision 1's opt-in wording amended by 0073) |
| [0058](0058-large-document-work-budgets.md) | Large documents use per-format work budgets and bounded partial coverage | Accepted (maintainer decision, 2026-12-03; OCR pass bound and continuation priority superseded in part by 0060) |
| [0059](0059-plan-driven-change-process.md) | Plan-driven change process (supersedes 0017 decision 1 and 0029 decisions 3 and 6) | Accepted (maintainer decision, 2026-12-04) |
| [0060](0060-incremental-ocr-passes.md) | An OCR pass ends at a wall-clock budget (supersedes in part 0058 decisions 2 and 7) | Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029) |
| [0061](0061-speed-test-methodology-and-auto-tie-rule.md) | Provider speed tests measure a stable median, and a tie keeps CPU (refines 0053 decision 7, 0025 decision 1) | Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029) |
| [0062](0062-installer-budget-200-mb.md) | D1 installer budget becomes 200 MB (supersedes 0040's D1 value only) | Accepted (maintainer, 2026-12-04) |
| [0063](0063-linux-minimum-ubuntu-24-04.md) | The Linux minimum is Ubuntu 24.04 (glibc 2.39) | Accepted (maintainer, 2026-12-04) |
| [0064](0064-memory-pressure-relief.md) | Memory-pressure relief and R3 at 1.75 GB (supersedes 0040's R3 value only) | Accepted (delegated: llm:deepseek-v4.1-flash-fast@revision-unavailable, 2026-12-05, ADR-0029; same-model-family limitation) — decisions 2, 3, and 5 and runtime-ceiling coupling superseded by [0071](0071-memory-footprint-and-pressure-liveness.md) |
| [0065](0065-embedding-cache-orphan-grace.md) | Embedding-cache rows of deleted units are reclaimed after a 24-hour grace | Accepted (maintainer, 2026-12-05) |
| [0066](0066-compact-sqlite-v11-storage.md) | Compact SQLite storage v11: `f16le` cache, zstd passages, contentless FTS5, no `file_contents` | Accepted (delegated: llm:deepseek-v4.1-flash@2026-12-05, ADR-0029) |
| [0067](0067-mmap-int8-flat-vector-backend.md) | External memory-mapped `flat-int8-mmap` vector backend (supersedes 0034 and 0048's vector line) | Accepted (delegated: llm:deepseek-v4.1-flash@2026-12-05, ADR-0029) |
| [0068](0068-structure-aware-chunking-default.md) | Structure-aware `384/48` chunking with the heading header is the target (supersedes 0033 decisions 1–2 and 0048's chunker line) | Superseded for the deployed default switch by [0069](0069-defer-structure-chunking-default.md); the recipe selection and evidence remain binding |
| [0069](0069-defer-structure-chunking-default.md) | Keep the PoC `1200/200` window deployed until the chunking bake-off and smoke gate authorize the switch | Accepted (delegated: llm:deepseek-v4.1-flash@2026-12-05, ADR-0029); decision 1 partially superseded for the short-document floor by [0090](0090-short-document-passage-floor.md) |
| [0070](0070-query-time-high-df-lexical-pruning.md) | Query-time high-DF pruning on unquoted FTS5 `OR` queries (refines 0030) | Accepted (maintainer directive, 2026-12-05); decisions 2, 6, and 7 changed by [0109](0109-the-words-of-a-query-are-read-once.md) |
| [0071](0071-memory-footprint-and-pressure-liveness.md) | Dynamic host-RAM memory budget, footprint reduction, escalating relief, and guaranteed indexing liveness (supersedes 0064 decisions 2, 3, 5) | Accepted (maintainer directive, 2026-12-05) |
| [0072](0072-linux-packages-and-tag-releases.md) | Publish Windows and Linux packages (including RPM) from a tag; macOS leaves the public matrix (amends SPEC-0015 §4.1/R1/R33) | Accepted (maintainer directive, 2026-12-05) |
| [0073](0073-first-run-webgpu-and-onboarding-calibration.md) | Hardware-conditional WebGPU in first-run provisioning and an onboarding calibration step (amends 0053 decisions 1, 8, 9; 0016 decision 3; 0025 item 5; 0057 decision 1; P1, D1, D2, and 0061 unchanged) | Accepted (delegated: llm:mistral-large-4@revision-unavailable, 2026-12-06, ADR-0029; same-model-family limitation) |
| [0074](0074-release-site-trigger.md) | Tag releases trigger the site via `workflow_run`; manual releases use a site workflow dispatch (amends 0072 decision 4) | Accepted (maintainer directive, 2026-12-06) |
| [0077](0077-document-context-enrichment.md) | Zero-model deterministic document context enrichment (`T1a`: bilingual date normalization, table linearization, de-noised passage-0 head, schema v12) | Accepted (maintainer `/goal` directive + Wave 2 bake-off, 2026-12-06) |
| [0075](0075-code-semantic-distillation.md) | Structured 5-family code extraction and semantic distillation for `FileClass::Code` (amends SPEC-0008 v0.16) | Accepted (maintainer directive, 2026-12-06) |
| [0076](0076-global-shortcut-and-autostart.md) | Global shortcut activation (`Alt+Space` default, configurable in Settings) and opt-in start-at-login in the system tray (`--autostart`) | Accepted (maintainer directive, 2026-12-06) |
| [0078](0078-opt-in-standalone-image-ocr.md) | Opt-in standalone image OCR (PNG, JPEG, WebP, TIFF, BMP) with size and relevance filters | Accepted (maintainer directive, 2026-12-07); decision 2 for TIFF (first page only) superseded by [0106](0106-every-file-can-be-found.md); the limit of pixels in decision 4 changed by [0107](0107-a-page-that-is-too-large-is-made-smaller.md) |
| [0079](0079-default-indexing-exclusions-and-hidden-files.md) | Default indexing exclusions (dotfiles/dotfolders, OS hidden/system attributes, `.env`/encrypted/vault/key files, disk images, temp/lockfiles, build/output folders) and `.vhd` removal from Appendix A | Accepted (maintainer directive, 2026-12-07) |
| [0080](0080-search-history-deduplication.md) | Deduplicate local search history by exact query and canonical filters (supersedes 0045 decision 4) | Accepted (maintainer directive, 2026-12-07) |
| [0081](0081-rerank-reaggregation-s6-budget-and-ocr-context.md) | Prefix-isolated rerank reaggregation, S6 500 ms budget (amends 0027, 0040), OCR `doc_context` & reranker prepend (extends 0077), and `token_budget` gate | Accepted (maintainer approval, 2026-12-07; Wave 4 `token_budget` default pending report); decision 2 for files without text changed by [0106](0106-every-file-can-be-found.md) |
| [0082](0082-desktop-search-result-limit.md) | Configurable desktop search result limit | Accepted (maintainer directive, 2026-12-07) |
| [0083](0083-relevance-funnel-filename-scoring-and-identifier-clause.md) | Relevance funnel defaults: `FilenameScoring::Scored` (supersedes 0031 decision 2 for progressive default), `IdentifierContext::Scored` + short-identifier phrase, and Identifier RRF `lexical = 2.0` (supersedes 0054 Identifier row only) | Accepted (delegated: llm:antigravity@revision-unavailable, 2026-12-08, ADR-0029; same-model-family limitation); its frozen v1 path (decision 1) ends with [0105](0105-a-measurement-names-what-it-measured-and-expires.md); decision 2 (which files the table of names holds) superseded by [0106](0106-every-file-can-be-found.md); decisions 2 and 3 changed by [0109](0109-the-words-of-a-query-are-read-once.md) |
| [0084](0084-preview-rendering-boundary.md) | Preview rendering boundary: PDFium page worker, neighbor-passage text context, normalized SVG highlight overlays, and zero new runtime dependencies | Accepted (maintainer directive, 2026-12-08; decision 5 amended by [0088](0088-markdown-and-html-preview.md), [0089](0089-structured-office-and-odf-preview.md)); decision 3 changed by [0109](0109-the-words-of-a-query-are-read-once.md) |
| [0085](0085-navigational-filename-fusion-weight.md) | Pre-registered `Navigational` filename fusion weight sweep | Accepted — outcome **not adopted** (pre-registered rule of the maintainer-approved plan, 2026-12-08) |
| [0086](0086-filename-digit-terms-and-navigational-rerun.md) | One-character numeric filename terms, and the `Navigational` row `filename 4 : lexical 1 : dense 1` (supersedes that row of 0054) | Accepted (pre-registered rules of the maintainer-approved plan, 2026-12-08); its unchanged `baseline_config` (decision 1) ends with [0105](0105-a-measurement-names-what-it-measured-and-expires.md); decision 1 changed by [0109](0109-the-words-of-a-query-are-read-once.md) |
| [0087](0087-text-encoding-detection-and-backfill.md) | Layered text encoding detection (`encoding_rs` + `chardetng`), schema v13 `lossy_replacements` persistence, and one-time async `U+FFFD` backfill | Accepted (maintainer approval via plan `2026-12-08-text-encoding-detection-and-backfill`, 2026-12-08) |
| [0088](0088-markdown-and-html-preview.md) | Markdown and HTML visual preview: `marked` React renderer, zero-dependency HTML sanitizer, and `iframe sandbox=""` Blob URL isolation (amends 0084 decision 5) | Accepted (maintainer approval, 2026-12-08) |
| [0089](0089-structured-office-and-odf-preview.md) | Structured Office and OpenDocument preview: zero-dependency bounded DTOs and pure-React rendering (amends 0084 decision 5) | Accepted (maintainer approval, 2026-12-08) |
| [0090](0090-short-document-passage-floor.md) | Every text-bearing document yields a passage: the short-document floor (partially supersedes 0069 decision 1) | Accepted (maintainer approval, 2026-12-09) |
| [0091](0091-extractor-recipe-versions.md) | Extractor recipe versions: per-format version, per-file stamp (schema v14), and a per-root `ExtractorUpgrade` sweep that re-extracts a bumped format's files once | Accepted (maintainer approval, 2026-12-09); decisions 2 and 4 extended by [0106](0106-every-file-can-be-found.md) (a second version for files without text) |
| [0092](0092-watcher-safety-and-typed-health-issues.md) | Watcher safety, typed health issues, and runtime watch state | Accepted (maintainer, with pull request 214, 2026-12-09) |
| [0093](0093-windows-webgpu-adapter-selection.md) | Named Windows GPU selection through a verified native WebGPU adapter and adapter-specific calibration | Superseded by [ADR-0094](0094-cross-platform-webgpu-adapter-selection.md) |
| [0094](0094-cross-platform-webgpu-adapter-selection.md) | Cross-platform physical WebGPU adapter selection: the runtime pack owns the adapter list; verified LUID on Windows and Vulkan device/driver UUID on Linux; the desktop contract is unchanged | Accepted (maintainer direction, 2026-12-11, ADR-0029) |
| [0095](0095-startup-critical-path.md) | Startup readiness: first paint before the engine, a validated persisted high-DF memo, and an idle clean-shutdown stamp (supersedes ADR-0070 decision 5) | Accepted (maintainer direction, 2026-12-11; plan `2026-12-11-startup-critical-path`) |
| [0096](0096-background-store-verification.md) | Verify the store behind the window: deferred page, FTS5 and vector checks after open, lanes wait for the page check, damaged index instances rebuild themselves (supersedes ADR-0095 decision 3 in part) | Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029; plan `2026-12-22-large-index-responsiveness`) |
| [0097](0097-status-is-read-not-computed.md) | Index status is read from per-file rows the writer keeps, not computed: schema v15, background counting with a `counting` state, budget R7 (supersedes ADR-0096 decision 3 in part) | Accepted (delegated 2026-12-23; plan `2026-12-22-large-index-responsiveness`) |
| [0098](0098-a-delete-does-not-merge-the-full-text-index.md) | A delete does not merge the full-text index: large deletes stay out of the merge allowance of FTS5, and idle steps do the merge | Accepted (delegated, 2026-12-23; plan `2026-12-23-bounded-fts-merge`) |
| [0099](0099-an-exit-has-a-limit.md) | An exit has a limit: one deadline for all steps, the writer is stopped, the user's writes are kept, and a stopped folder removal is finished by the next start | Accepted (delegated, 2026-12-23; plan `2026-12-23-bounded-fts-merge`) |
| [0100](0100-indexing-memory-goes-when-idle.md) | Indexing memory goes when the engine is idle: the text model leaves an accelerator 120 s after the last indexing job, and at the next job or idle tick after the accelerator failed | Accepted (delegated, 2026-12-23; plan `2026-12-23-idle-gpu-memory-and-code-coverage`) |
| [0101](0101-user-exclusions.md) | The user excludes subfolders and name patterns: globs in one list, subfolders per folder, one decision point, and `Temp`/`tmp` directly under a drive as fixed exclusions (extends ADR-0079) | Accepted (delegated, 2026-12-23; plan `2026-12-23-user-exclusions`) |
| [0102](0102-idle-lanes-sleep-until-an-event-or-a-deadline.md) | Idle lanes sleep until an event or a deadline: every store commit is announced, every idle task has a deadline, and a 30 s safety check reports forgotten wake-ups | Accepted (delegated, 2026-12-23; plan `2026-12-23-event-driven-lanes`) |
| [0103](0103-the-cpu-takes-over-from-a-busy-card.md) | The CPU takes over from a busy graphics card: indexing compares both on real batches, a full card is not loaded, searches use the CPU when it is not slower, and the status bar says so (extends ADR-0053, ADR-0100) | Accepted (delegated, 2026-12-24; plan `2026-12-24-busy-gpu`) |
| [0104](0104-function-words-leave-the-full-text-query.md) | Function words leave the full-text query: a Portuguese and English list gated by the corpus, and short wide prefixes searched as whole words (amends ADR-0070) | Accepted (maintainer directive, 2026-12-25; plan `2026-12-25-common-words-in-search`); decisions 1 to 3 changed by [0109](0109-the-words-of-a-query-are-read-once.md) |
| [0105](0105-a-measurement-names-what-it-measured-and-expires.md) | A measurement names what it measured, and expires: one search for the application and every benchmark, records that name pipeline, corpus, and questions, distinct questions of at least 50 for each group, and `sdc-desk` as the deciding set (ends the frozen search of ADR-0051, 0054, 0083, 0086) | Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-25, ADR-0029; same-model-family limitation) |
| [0106](0106-every-file-can-be-found.md) | Every file can be found: a file without text is a result, a scan has its own identity, copies are joined as documents, typed filters act before the cut, `in:` takes the name of a folder, exact searches read the name, and an index that does not answer takes only its own answers away (changes ADR-0055, 0078, 0081, 0083, 0091) | Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); decision 10 extended by [0107](0107-a-page-that-is-too-large-is-made-smaller.md) (pictures without text are read again once, too) |
| [0107](0107-a-page-that-is-too-large-is-made-smaller.md) | A page that is too large for text recognition is drawn smaller, and a picture up to 40 million pixels is reduced, instead of being refused; an update tries failed pages again once (changes ADR-0078, 0106) | Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation) |
| [0109](0109-the-words-of-a-query-are-read-once.md) | The words of a query are read once: one list of words with their forms (singular and plural in Portuguese and English, pieces, joined spellings) for the full text, the names, the type of the query, the snippet, and every preview; whole words in place of starts of words; a word counts once whatever its form; what a code is (changes ADR-0046, 0055, 0070, 0083, 0084, 0086, 0104) | Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation) |
