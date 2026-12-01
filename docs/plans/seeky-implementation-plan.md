# Seeky Implementation Plan

| Field | Value |
|---|---|
| Status | Active |
| Version | 2.3 (one status row per phase; work-package status tracking in §15) |
| Date | 2026-12-01 |
| Supersedes | Plan v1.1 (2026-11-26) and the archived Python-era plans |
| Current release | 0.1.0 (milestones M0 "runnable PoC" and M1 "live incremental index" complete); 1.0 is the first release, no phase has been versioned yet |
| Target | 1.0.0 — CPU-first, NPU-ready local neural IR engine with a thin desktop shell |

Precedence: [`../product/vision.md`](../product/vision.md) → Accepted
[ADRs](../adr/README.md) → Accepted [specs](../specs/README.md) →
[architecture](../architecture/README.md) → this plan. If this plan conflicts
with a higher document, the higher document wins and this plan is corrected.

---

## 1. Mission and definition of success

Build the best **Local Neural Information Retrieval Engine** for ordinary
computers: exceptionally fast, accurate, multilingual (pt and en first) semantic
search over the user's files, CPU-first, NPU-ready, private, offline, and
search-only.

Seeky 1.0 is successful when, on CPU-only reference hardware (tier T1) with
~1M indexed passages:

1. Results start appearing within **30 ms** and the hybrid ranking within
   **120 ms** (p95); refined results within **400 ms**.
2. The default pipeline is **significantly better** than BM25-only, the PoC, and
   any single retriever on the Seeky Desktop Corpus, with no language slice
   regressing.
3. A changed file is findable by words in **≤ 2 s** and by meaning in
   **≤ 10 s**; renames never trigger re-embedding; offline edits are reconciled
   at startup.
4. The installer is **≤ 25 MB**, search works immediately after install, and the
   default model download is **≤ 350 MB** ([ADR-0037](../adr/0037-d2-default-download-350-mb.md)).
5. Every one of those claims is backed by a committed benchmark report.

Budget and gate IDs (S1–S5, I1–I5, R1–R6, D1–D2, O1–O4, V1–V5, Q1–Q8) are defined in
[`../benchmarks/methodology.md`](../benchmarks/methodology.md); they are
provisional until locked by ADR at the end of Phase 1.

## 2. Principles → engineering consequences

| Principle | What it forces in this plan |
|---|---|
| CPU-first | Budgets measured CPU-only on T1; models selected for batch-1 latency and indexing throughput on CPU; GPU only through the opt-in WebGPU pack that runs the same models ([ADR-0053](../adr/0053-webgpu-replaces-cuda.md)) |
| NPU-ready | ONNX Runtime EPs (OpenVINO, QNN, VitisAI, CoreML); Intel NPU reach checked in the WP-0.6 gate (K3); parity-on-load; static shapes; compiled caches; Phase 5 |
| Local-first | No content in network requests or logs; provisioning is the only network use |
| Performance-first | Budgets defined before code; perf harness in Phase 1; interference and stage latency are gates |
| Multilingual-first | Language-sliced evaluation; pt/en analyzers; cross-lingual queries; en/pt UI |
| Search-only | No generative features; VLMs only as gated OCR transcribers (ADR-0021); no generated image captions; answer layer removed from the roadmap; no HTTP/MCP/CLI product surface |
| Benchmark-driven | Harness and baseline precede retrieval work; every component chosen by bake-off with an ADR; the inference engine (ONNX Runtime) validated by a priority-zero gate with predeclared kill criteria (WP-0.6); models compared as deployed (ONNX variant + quantization + provider) |
| Model-agnostic core | Model manifest + traits; index generations; modality-aware contracts and embedding channels (ADR-0023, WP-2.13); no hardcoded dimensions or paths |
| Engine-first | Cargo workspace with UI-independent engine; Tauri becomes a thin shell in Phase 0 |

## 3. Methodology: Spec-Driven + Benchmark-Driven Development

### 3.1 The loop (every work package)

```text
1. Pick a work package (WP) whose dependencies are done.
2. Spec:   ensure its SPEC is Accepted (write/extend it first if not).
3. Gate:   state tests and benchmark gates before coding.
4. Tests:  write failing tests (unit, property, integration, fuzz) for the spec IDs.
5. Build:  implement the smallest change that passes; keep crates within boundaries.
6. Check:  fmt, clippy -D warnings, tests, cargo-deny, TS build, smoke eval.
7. Prove:  run seeky-bench when the WP touches quality/perf; write the report.
8. Record: in the same commit, the WP's row in §15.3, spec requirement status, ADR (if a
          default changed), audit rows, CHANGELOG (checklist: AGENTS.md §4 step 8).
```

### 3.2 Roles

| Role | Typical actor | Responsibility |
|---|---|---|
| Product owner / maintainer | Human | Owns the vision and the hard stops (ADR-0029 decision 5); reviews the decision log and may revert any delegated decision |
| Acceptance reviewer | Agent (separate session, not the author) | Accepts specs and ADRs; ADR-0029 |
| Orchestrator | Agent | Writes wave briefs, runs workers, merges green reviewed PRs, decides and logs per ADR-0029 |
| Spec author | Agent or human | Writes specs from architecture + plan |
| Implementer | Agent | Implements an Accepted spec within named crates |
| Benchmark runner | Agent on reference hardware, or human | Runs `seeky-bench`, writes reports |
| Reviewer | Agent + human | Checks spec conformance, invariants, evidence |

WPs marked **[human: …]** need hardware, VMs, or a person. They go to the
§16 Maintainer queue and never block other work (ADR-0029). Everything else
is agent-ready once its spec is Accepted, including delegated acceptance.
Judgments (**[human: judgments]**) follow ADR-0026: a model reviewer may
verify them.

### 3.3 Work package format

Each WP below lists: goal, spec, dependencies, deliverables, and exit evidence.
WPs inside a phase may run in parallel unless a dependency says otherwise; two
WPs that edit the same crate module are sequenced by the orchestrator.

## 4. Baseline and gap analysis (as built, 0.1.0)

| Area | As built | Gap to target |
|---|---|---|
| Structure | Single Tauri crate `apps/seeky/src-tauri`; engine and UI coupled | Engine-first workspace (Phase 0) |
| Storage | One SQLite connection behind a mutex; FTS5; f32 BLOBs | Single-writer actor + WAL readers; pluggable indexes; generations (Phase 2–3) |
| Retrieval | Chunk-level BM25 + filename + exact cosine + RRF | Query routing, document layer, dedupe, length correction, reranking, diversity, snippets, progressive stages (Phase 4) |
| Models | `gety-embed-v0` read from a Gety install; `DIM = 384` hardcoded | Manifest-driven, benchmark-selected models (Phase 2) |
| Inference | ORT CPU, ORT CUDA, native OpenVINO NPU (two engines) | ONNX Runtime only (ADR-0019), validated by WP-0.6; CPU-first session design; NPU via ORT EPs (post-1.0); WebGPU as an opt-in pack with the same models ([ADR-0053](../adr/0053-webgpu-replaces-cuda.md); Phases 0, 2, 5, 6, 7) |
| Indexing | Full scan + watcher; size/mtime skip; per-file transactions | Durable jobs, two-speed lanes, embedding cache, reconcile, governor (Phase 3) |
| Extraction | PDFium, DOCX, XLSX, PPTX, HTML, text; char-based chunks | Structured blocks, locators, more formats, fuzzing, token/structure-aware chunks, OCR (Phase 3) |
| Evaluation | None | Harness, SDC corpus, public sets, perf harness, B0 (Phase 1) |
| Distribution | `--no-bundle` exe + LFS OpenVINO IR | Slim installer, signed R2 assets, lexical-first (Phase 6) |
| UI | Dark-only, English-only, backend picker on main settings | en/pt, light/dark, progressive results, diagnostics hidden (Phase 7) |
| Tests | 9 Rust tests: 4 hardware-free, 5 behind the `hw-tests` feature (local assets/hardware) | CI matrix, property/fuzz/integration/E2E, smoke eval gate |

Verified PoC evidence: [`../validation/seeky-poc-validation.md`](../validation/seeky-poc-validation.md).
Conformance of the PoC with the ADRs, including deviations not listed above
(mixed vector spaces across backends, indexing blocked without a model, search
waiting on indexing locks, arbitrary-path file opening) and the WP that closes
each one: [`../validation/poc-conformance-audit.md`](../validation/poc-conformance-audit.md).

## 5. Target architecture (summary)

```text
apps/desktop (Tauri shell, React UI)  ──commands/channels──►  seeky-engine
                                                                 │
     ┌─────────────── seeky-search ◄────────────┐                │
     │  query routing · retrieval · fusion ·     │                │
     │  document layer · rerank · diversity ·    │      scheduler · watcher · reconcile
     │  snippets · progressive stages            │      two-speed indexing pipeline
     └──────┬──────────────────────┬────────────┘                │
            ▼                      ▼                              ▼
       seeky-store            seeky-infer                   seeky-extract
  SQLite (truth) · lexical ·  ORT sessions · EPs ·      extractors · lang ID ·
  filename · vectors · cache  manifests · tokenizers    chunker · OCR adapter
            ▲
     seeky-provision (assets)      seeky-eval + tools/seeky-bench (measurement)
```

Details: [overview](../architecture/overview.md) ·
[indexing](../architecture/indexing.md) ·
[retrieval engine](../architecture/retrieval-engine.md) ·
[inference and models](../architecture/inference-and-models.md) ·
[provisioning](../architecture/distribution-and-provisioning.md).

## 6. Roadmap overview

| Phase | Name | Version | Track | Depends on |
|---|---|---|---|---|
| 0 | Foundations: engine extraction, CI, ORT validation gate | 0.2.0 | Engine | — |
| 1 | Measurement first: harness, corpus, baseline B0 | 0.2.x | Engine | 0 |
| 2 | Engine core v2: model abstraction, storage, component bake-offs | 0.3.0 | Engine | 1 |
| 3 | Indexing engine v2 | 0.4.0 | Engine | 2 |
| 4 | Ranking engine v2: hierarchical and progressive | 0.5.0 | Engine | 2 (3 for dedupe signatures) |
| 5 | Execution providers: WebGPU (1.0), NPU (post-1.0) | 0.5.x | Acceleration | WP-2.1 |
| 6 | Slim provisioning and distribution | 0.6.0 | Distribution | WP-2.1 (6.1–6.3), WP-2.6 (6.4) |
| 7 | Desktop experience | 0.7.0 | UX | WP-0.3 (7.1, 7.2), WP-4.3 (7.3) |
| 8 | Scale, hardening, cross-platform (beta) | 0.9.0 | All | 3, 4, 5, 6, 7 |
| 9 | Release 1.0 | 1.0.0 | All | 8 |
| 10 | Visual retrieval (optional pack) | 1.1.0, or 1.0 if pulled in | Visual (optional) | WP-2.13; 3, 4, 6 (10.1–10.2 can start after WP-1.3 and WP-2.2) |

Critical path: **0 → 1 → 2 → 3 ∥ 4 → 8 → 9**. Tracks Acceleration,
Distribution, and UX run in parallel once their dependencies land. Phase 10 is
**off the 1.0 critical path** ([ADR-0023](../adr/0023-multimodal-ready-engine.md));
its only Phase 2 cost is WP-2.13 (modality-aware contracts).

```text
Phase 0 ─► Phase 1 ─► Phase 2 ─┬─► Phase 3 ─┐
   │                    │      └─► Phase 4 ─┼─► Phase 8 ─► Phase 9
   │                    ├─► Phase 5 ────────┤
   │                    └─► Phase 6 ────────┤
   └─► Phase 7 (7.1–7.2 early; rest after WP-4.3) ┘

Phases 3 + 4 + 6 ─► Phase 10 (optional visual pack; 10.1–10.2 screening may start early)
```

---

## 7. Phases and work packages

### Phase 0 — Foundations: engine extraction, CI, ORT validation gate

**Goal:** make the engine a headless, testable workspace without changing
behavior, give agents a reliable build/test loop, and validate the inference
engine before anything is built on it (priority zero).

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 0.1 | Cargo workspace skeleton; shared lints (`clippy` pedantic subset, `unsafe_code = "deny"` outside audited modules), profiles, toolchain pin; rename `apps/seeky` → `apps/desktop` (update paths in `.githooks/pre-commit` and `.github/workflows/ci.yml`) | SPEC-0001 | — | `Cargo.toml` workspace, `rust-toolchain.toml`, crate stubs |
| 0.2 | Extract engine crates from the PoC (`core`, `extract`, `infer`, `store`, `search`, `engine`) with **no behavior change**; add a golden search test (fixed corpus → identical ranked output) | SPEC-0001, SPEC-0002 v1 | 0.1 | Crates; PoC tests pass in new locations; golden test |
| 0.3 | Tauri shell becomes a thin adapter over the `Engine` API; no SQLite/model/filesystem access from the shell; files are opened by document ID, never by a path supplied by the webview (audit A8) | SPEC-0002 v1 | 0.2 | `apps/desktop/src-tauri` reduced to commands + wiring |
| 0.4 | CI: format checks (rustfmt + Prettier, `format` job and pre-commit hook), clippy `-D warnings`, hardware-free tests, `cargo-deny` (licenses/advisories/bans), TypeScript typecheck + build; compile check on Windows, Linux, macOS; hardware tests behind a feature flag | — | 0.1 | CI workflow; green on `main` |
| 0.5 | Process scaffolding: AGENTS.md, ADR/spec/report templates, PR template | — | — | `AGENTS.md`, `CLAUDE.md`, templates, PR template |
| 0.6 | **[human: T1 access or T1-emulated profile] Priority zero — ORT validation gate:** first version of `tools/model-export`; one representative model per role (two embedders, a reranker, a PP-OCR-class pipeline, a ~1B transcription VLM as split graphs) exported to ONNX in fp32/int8/int4 variants; parity; speed, RSS, load time, and runtime size on T1 CPU-only; Intel NPU through the OpenVINO EP; kill criteria K1–K4 ([methodology §8.7](../benchmarks/methodology.md)) | report | — | Gate report in `docs/benchmarks/results/`; ADR-0019 stands, or WP-2.3 is triggered for the failing role |

**Exit evidence:** golden test identical before/after; app runs from
`apps/desktop`; `cargo tree` shows no engine crate depending on `tauri`; CI
green; WP-0.6 gate report committed with its outcome. Desktop smoke evidence
for index reopen, PDF open, and Python reveal is in the
[Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md).

### Phase 1 — Measurement first: harness, corpus, baseline

**Goal:** be able to measure quality and performance of any pipeline
headlessly, and measure where the PoC stands (B0). No ranking work starts
before this phase exits.

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 1.1 | `seeky-eval`: BEIR-layout + SDC loaders, graded qrels, nDCG/MRR/Recall/Success, duplicate and diversity metrics, paired randomization/bootstrap, JSON + Markdown report writer | SPEC-0003 | 0.2 | Crate with unit-tested metrics (checked against reference values) |
| 1.2 | `tools/seeky-bench`: `index`, `eval`, `perf`, `compare`, `report` over the `Engine` API; environment capture; config hashing | SPEC-0003 | 1.1, SPEC-0002 v1.1 evaluation extension (accepted) | CLI; reproducible runs |
| 1.3 | SDC generator v1 from pinned, redistributable sources; format renderers (incl. scanned variants); duplicate/version/boilerplate injection; `sdc-smoke` committed, `sdc-s` generated | SPEC-0004 | 0.2 | `bench/corpora/sdc/` |
| 1.4 | **[human]** Queries and graded document/passage judgments v1 (≥ 600 queries, 9 categories, dev/test split); LLM-drafted items verified by a human or a model reviewer (ADR-0026) | SPEC-0004 | 1.3 | `bench/qrels/` |
| 1.5 | Public dataset scripts (MLDR, MIRACL, mMARCO-pt with constructed pt↔en pairs, Quati after license check, BEIR subsets) | SPEC-0003 | 1.1 | `bench/datasets/` manifests + scripts |
| 1.6 | Perf harness: per-stage latency, query-embedding latency, throughput, time-to-searchable, interference, RSS, disk, startup | SPEC-0003 | 1.2 | `seeky-bench perf`; inherits the SPEC-0002 v1.1 evaluation extension |
| 1.7 | **[human: T1 access]** **B0 report**: PoC pipeline vs BM25-only, dense-only, filename-only, Gety-style 0.2/0.8 reference; all budgets measured; then **lock budgets** by ADR | — | 1.3–1.6 | `docs/benchmarks/results/<date>-baseline-b0/`, ADR "Locked budgets v1" |
| 1.8 | CI smoke gate: `sdc-smoke` nDCG@10 over the eight non-code categories (≤ 1.0 drop vs `main`) + ranking invariants; code-enabled results reported separately | SPEC-0003 | 1.2, 1.3, 1.4 (`sdc-smoke-v1` verified) | CI job |

**Pre-WP-1.2 evaluation API extension:** before WP-1.2, WP-1.6, or B0 claims
results, accept a behavior-preserving SPEC-0002 v1.1 extension providing
evaluation result depth ≥100 (recommended ≤1,000), read-only stage and
query-embedding telemetry, and structured metadata filters. Default single-stage
search and all product behavior remain unchanged until progressive API v2.

**Exit evidence:** B0 report committed; budgets locked; CI smoke gate active.

### Phase 2 — Engine core v2: model abstraction, storage, component bake-offs

**Goal:** replace PoC shortcuts with the model-agnostic runtime and pluggable
storage, then select the core components by bake-off.

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 2.1 | Model manifest (ONNX variants per precision and provider); `Embedder`/`Reranker`/`OcrEngine` traits; ONNX Runtime latency vs throughput sessions; greedy decode loop for transcription models; tokenizer from manifest; parity tests; remove `DIM = 384` and Gety path discovery (dev overrides only) | SPEC-0005 | Phase 1 | `seeky-infer` v2 |
| 2.2 | `tools/model-export` v2 and the **bake-off toolchain**: ONNX export (incl. split graphs for transcription models), quantization matrix (fp16, int8 dynamic/QDQ, int4), provider variants, parity vectors, `model.json`; Stage A screening runner (reference runtime, cached outputs scored by `seeky-eval`); `seeky-bench bakeoff` | SPEC-0005 | 2.1, 1.2, 0.6 | Reproducible export + screening scripts ([methodology §8](../benchmarks/methodology.md)) |
| 2.3 | **Conditional — only if WP-0.6 fires a kill criterion:** challenger-engine bake-off for the failing role only (llama.cpp/GGUF, native OpenVINO IR, …), with full deployment cost and the new-engine margin ([methodology §8.6](../benchmarks/methodology.md)) | report | 0.6, 2.2 | Report + superseding ADR for that role, or confirmation of ADR-0019 |
| 2.4 | Store v2: schema (`files`, `passages`, `jobs`, `generations`, `embedding_cache`, `models`), migration from the PoC DB, single-writer actor, WAL reader pool | SPEC-0006 | Phase 1 | `seeky-store` v2 + migration tests |
| 2.5 | `LexicalIndex`, `FilenameIndex`, `VectorIndex` traits with as-built implementations behind them | SPEC-0006 | 2.4 | Trait-based retrieval adapters |
| 2.6 | **Bake-off: embedding models** (incl. Matryoshka dims, quantization matrix) per [candidates §1](../benchmarks/candidates.md), on ONNX Runtime; multimodal-capable candidates compete on text merit only, with image capability as the ADR-0023 tie-breaker ([methodology §7](../benchmarks/methodology.md)) | report | 2.1, 2.2 (2.3 if triggered) | Report + ADR "Default embedding model" |
| 2.7 | **Bake-off: lexical engine and analyzers** (FTS5 vs Tantivy; pt/en stemming, stopwords, trigram) | report | 2.5 | Report + ADR |
| 2.8 | **Bake-off: filename/path index** | report | 2.5 | Report + ADR |
| 2.9 | **Bake-off: vector store and quantization** (exact, flat int8, binary + rescoring, USearch, sqlite-vec) at `sdc-s` and synthetic 1M | report | 2.5, 2.6 | Report + ADR |
| 2.10 | **Bake-off: chunking grid** (size, overlap, structure-aware, heading-path header) | report | 2.6 | Report + ADR |
| 2.11 | **OCR screening** (Stage 0 + Stage A) over [candidates §5](../benchmarks/candidates.md): license and name verification, then CER/WER, hallucination, and retrieval impact on the OCR screening set in reference runtimes; select ≤ 4 finalists per tier (CPU default, GPU opt-in) | report | 1.1, 1.3, 2.2 | Screening report; finalists for WP-3.8 |
| 2.12 | Implement winners behind traits; **B1 report** (new components, RRF fusion, no new ranking stages) | — | 2.6–2.10 | Report B1 |
| 2.13 | **Modality-aware contracts, no visual model** ([ADR-0023](../adr/0023-multimodal-ready-engine.md)): `modality` and locator on retrieval units and a `visual_units` table; embedding channels with one generation lineage each; manifest `modalities`, `space`, per-component variants, and `[image]` preprocessing; the image capability on `Embedder`; fusion over N retrievers; text-only behavior unchanged | SPEC-0005, SPEC-0006 | 2.1, 2.4 | Contracts + tests proving the text path is unchanged and never opens a vision session |

WP-2.11 runs in parallel with the other bake-offs; it needs no T1 time.
WP-2.13 adds fields and capabilities only; it selects no visual model and
moves no visual work onto the 1.0 critical path.

**Exit evidence:** component ADRs accepted; B1 beats B0 on Q1;
S1/S2 met at `sdc-s` on T1 CPU-only; OCR finalists named.

### Phase 3 — Indexing engine v2

**Goal:** a continuous, resumable, invisible indexer with two-speed lanes.

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 3.1 | Durable job queue, scheduler, resource governor (background priority, CPU share, search preemption, battery policy, memory ceiling; modes default/full speed/paused per ADR-0025) | SPEC-0007 | 2.4 | Scheduler + governor |
| 3.2 | Two-speed pipeline: fast lane (metadata, lexical, filename, signatures) and semantic lane (dynamic batching by token length) | SPEC-0007 | 3.1, 2.12 | Pipeline; gates I1, I2, S5 |
| 3.3 | Content-addressed embedding cache; rename/move/copy without re-embedding | SPEC-0007 | 3.2 | Gate I5 + cache hit-rate report |
| 3.4 | Structured extraction (blocks, locators, offsets) for all formats; add ODT, RTF, EPUB, EML/MBOX; extractor bake-off where alternatives exist; document vs source-code file classes with code indexing off by default ([ADR-0024](../adr/0024-source-code-indexing-opt-in.md)) | SPEC-0008 | 2.4 | Extractors + fidelity report |
| 3.5 | Extraction hardening: timeouts, memory caps, panic isolation, `cargo-fuzz` targets per format, malformed-file corpus | SPEC-0008 | 3.4 | Fuzz targets in CI (time-boxed) |
| 3.6 | Startup reconcile (parallel stat walk); bake-off of OS journals (USN, FSEvents) as accelerators | SPEC-0007 | 3.1 | Gate I4; ADR if a journal is adopted |
| 3.7 | Index generations: background blue/green rebuild, promotion, garbage collection | SPEC-0006 | 3.2 | Model swap without search downtime |
| 3.8 | **Bake-off: OCR, Stages B + C** on the WP-2.11 finalists (ONNX export, quantization matrix, O1–O4 on T1 CPU-only; GPU pack measured separately against the methodology §8.6 margin); `OcrEngine` integration as an optional pack with OCR provenance per file | SPEC-0009 | 2.11, 3.4 | Report + ADR (CPU default OCR; GPU pack yes/no); OCR lane |
| 3.9 | Language ID + per-language analyzer wiring | SPEC-0008 | 2.7, 3.4 | Language-aware lexical indexing |

**Exit evidence:** I1–I5 and S5 met at `sdc-s` on T1; fuzzing clean for the
agreed CPU-hours; crash-recovery tests pass; B2 report.

### Phase 4 — Ranking engine v2: hierarchical and progressive

**Goal:** the full retrieval contract, every mechanism ablated, progressive
delivery within budgets.

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 4.1 | Refactor into `seeky-search` stage modules; `RankingConfig`; property tests for the invariants | SPEC-0010 | 2.12 | Stage pipeline; invariants green |
| 4.2 | Query analysis and routing (quoted, identifier, filename-like, inline filters incl. pt/en dates, query class) | SPEC-0010 | 4.1 | Router + per-category report |
| 4.3 | Progressive search sessions (Instant/Hybrid/Refined), cancellation, query-embedding LRU | SPEC-0002 v2 | 4.1 | Gates S1, S2, S4 |
| 4.4 | Document layer: grouping, candidate caps, aggregation (signal ablations) | SPEC-0010 | 4.1 | Ablation report |
| 4.5 | Near-duplicate detection and collapsing (index-time SimHash, passage dedupe, boilerplate down-weighting) | SPEC-0010 | 4.4, 3.2 | Gate Q4 |
| 4.6 | Length-bias correction (BM25 tuning, dense/rerank calibration, document prior) | SPEC-0010 | 4.4 | Ablation report |
| 4.7 | **Bake-off: fusion** (RRF variants, convex combination, query-class weights) | report | 4.2 | Report + ADR (supersedes ADR-0003 only if a challenger wins) |
| 4.8 | **Bake-off: reranker** + integration (adaptive budget, score cache, fail-open, CPU vs NPU-only decision) | report | 4.4 | Gate Q6; ADR |
| 4.9 | Diversity (MMR) and final per-document limits | SPEC-0010 | 4.8 | Gate Q7 |
| 4.10 | Snippet engine + **bake-off: snippet scorer** (heuristic, bi-encoder, cross-encoder) | SPEC-0011 | 4.8 | Snippet report; ADR |
| 4.11 | *(gated)* **Bake-off: learned sparse retrieval** | report | 4.7 | Report; adopt only if it wins at equal latency |
| 4.12 | **B3 report**: full pipeline + leave-one-out ablations of every mechanism at `sdc-m` | — | 4.1–4.10 | Report B3 |

**Exit evidence:** Q1–Q7 and S1–S4 met at `sdc-m` on T1 CPU-only; every
mechanism has an ablation result; failing mechanisms ship disabled by config.

### Phase 5 — Execution providers: WebGPU pack (1.0), NPU (post-1.0) (parallel track)

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 5.1 | Execution-provider abstraction: hardware detection, parity-on-load, measured power-aware per-workload selection (ADR-0025), CPU fallback | SPEC-0012 | 2.1 | Provider layer |
| 5.2 | **[human: hardware]** Intel NPU: OpenVINO EP vs PoC native OpenVINO bake-off; shape buckets; compiled-model cache | SPEC-0012 | 5.1 | Report + ADR (native path kept only if it wins) |
| 5.3 | **[human: hardware]** Qualcomm QNN EP (Snapdragon X, Windows ARM64) | SPEC-0012 | 5.1 | Report |
| 5.4 | **[human: hardware]** AMD VitisAI EP (Ryzen AI) | SPEC-0012 | 5.1 | Report |
| 5.5 | Apple CoreML EP (with Phase 8 macOS port) | SPEC-0012 | 5.1 | Report |
| 5.6 | Windows ML as an EP supplier: evaluation | SPEC-0012 | 5.1 | Report + decision |
| 5.7 | Freeze the PoC CUDA path: remove from auto-selection and defaults; keep code only behind a dev feature until removal (the code, the feature, and the freeze were then removed by WP-5.10, ADR-0053) | — | 5.1 | ADR-0016 compliance |
| 5.8 | Cancelled (ADR-0053): was the CUDA execution provider under ADR-0050; CUDA is removed, never implemented | — | — | None |
| 5.9 | Cancelled (ADR-0053): was the CUDA pack gate under ADR-0050 | — | — | None |
| 5.10 | WebGPU execution provider (ADR-0053): register the native WebGPU EP plugin from the asset cache, per-component parity-on-load against the CPU reference, measured per-workload `Auto`, `Explicit(WebGpu)`, power rule (background on AC only), typed refusals, and the `ort` 2.0.0-rc.15 / ONNX Runtime 1.32.x runtime upgrade; delete the `cuda-poc` feature, `ProviderKind::Cuda`, and the freeze refusal | SPEC-0012 v0.6 | 5.1, 5.7 | WebGPU provider with CPU fallback; hardware-free tests; `hw-tests` on the workstation GPU |
| 5.11 | **[this workstation: supported GPU]** WebGPU pack gate report (ADR-0053 decision 10): parity per component, indexing passages/s vs CPU (≥ 2.0×), query p50/p95, S5, R6, peak RSS/VRAM, pack download/installed bytes per platform; Linux/macOS rows when the hardware lanes exist | SPEC-0012 v0.6 | 5.10, 6.8 | Report; pack offered in 1.0 or not (superseding ADR if not) |

**Exit evidence (1.0, [ADR-0038](../adr/0038-release-1-0-cpu-only-npu-deferred.md) as amended by [ADR-0053](../adr/0053-webgpu-replaces-cuda.md)):**
WP-5.1, WP-5.7, WP-5.10, and WP-5.11: the provider layer resolves to CPU with
parity-checked fallback, auto mode never selects a provider slower than CPU for
a workload, R6 is met on CPU, and the WP-5.11 report decides whether the WebGPU
pack is offered in 1.0. WP-5.2 to WP-5.6 (NPU vendors, Windows ML)
are deferred post-1.0; their exit evidence (an NPU validated with vector
parity, compiled caches, energy per 1k passages) applies when they resume.

### Phase 6 — Slim provisioning and distribution (parallel track)

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 6.1 | Manifest schema v2 compiled into the app, CI-only publishing to a GitHub release ([ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md); was Ed25519 signing to R2) | SPEC-0013 | 2.1 | Schema, embedded manifest, publisher |
| 6.2 | `seeky-provision`: resumable download, verify, atomic install, versioned cache, repair, offline bundle import | SPEC-0013 | 6.1 | Crate + fault-injection tests |
| 6.3 | Capability model: lexical-first availability, semantic coverage per root, capability events | SPEC-0013, SPEC-0002 | 6.2, 3.2 | ADR-0018 behavior |
| 6.4 | Remove Gety dependency, bundled IR, and model LFS rule; PDFium in installer | SPEC-0013 | 2.6, 6.2 | Clean repository; D1 measured |
| 6.5 | License and notice pipeline (`cargo-deny`, asset notices, third-party notices view) | SPEC-0013 | 6.1 | Notices shipped with every asset |
| 6.6 | **[human: VMs]** Clean-machine validation: Windows x64 CPU-only, Windows x64 + supported GPU with the WebGPU pack (ADR-0053), Windows x64 + Intel NPU, Windows ARM64 + Qualcomm NPU | — | 6.2–6.5 | Validation record |
| 6.7 | Cancelled (ADR-0053): was CUDA pack provisioning under ADR-0050; no vendor origin, acceptance record, or CUDA asset ships | — | — | None |
| 6.8 | WebGPU pack provisioning (ADR-0053): the MIT `ExecutionProvider` asset and per-platform plugin files, atomic pack install/remove without a core-runtime swap, the ONNX Runtime 1.32.0 runtime asset, publisher pins, and pack size reporting outside D2 (Windows x64, Linux x64, macOS arm64) | SPEC-0013 v0.8 | 6.1, 6.2, 6.5 | Pack installable and removable; fault-injection and hash tests; sizes reported |

**Exit evidence:** provisioning acceptance criteria pass; D1/D2 met; no request
contains user data (verified by traffic capture).

### Phase 7 — Desktop experience (parallel track)

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 7.1 | i18n: en/pt catalogs, OS-locale detection, English fallback, CI catalog-parity check | SPEC-0014 | 0.3 | No hardcoded strings |
| 7.2 | Light/dark themes, OS default, override, contrast checks | SPEC-0014 | 7.1 | Themes |
| 7.3 | Progressive results UI over Tauri channels; stable reordering between stages; keyboard-first navigation; instant cancellation | SPEC-0014 | 4.3 | Search view v2 |
| 7.4 | Folders view: lexical/semantic coverage, health, pause/resume, exclusions | SPEC-0014 | 3.2, 6.3 | Folders view |
| 7.5 | Filters UI (folder, type, date, size) pushed into retrieval | SPEC-0014 | 4.2 | Filters |
| 7.6 | Settings and advanced diagnostics (providers, models, generation, self-check); "Index source code" control, off by default (ADR-0024) | SPEC-0014 | 5.1, 6.3 | Settings |
| 7.7 | Preview with highlights; open file at locator where supported | SPEC-0014 | 4.10 | Preview |
| 7.8 | Accessibility pass; component tests with mocked IPC; E2E smoke via WebDriver | SPEC-0014 | 7.1–7.7 | UI test suite |
| 7.9 | Strict Content Security Policy | SPEC-0014 | 7.3 | CSP enabled |
| 7.10 | Search history (ADR-0045): engine-owned store and retention (180 days, 1,000 entries), `Engine` record/list/delete/clear API, shell commands, History list in the Search view, Settings switch | SPEC-0014 + SPEC-0002 addenda (to draft) | 7.3, 7.6 | Search history |
| 7.11 | Cancelled (ADR-0053): was the CUDA pack in Settings under ADR-0050 | — | — | None |
| 7.12 | WebGPU pack in Settings (ADR-0053): pack row with download/installed size and MIT licence, install/remove and progress, `Explicit(WebGpu)` in the provider override, the background-indexing switch, the one-time offer, en/pt strings, user guide updates; retire the PoC CUDA strings | SPEC-0014 v0.7 | 7.6, 5.10, 6.8 | Settings surface |

**Exit evidence:** UX acceptance (keyboard, screen reader essentials,
contrast, no untranslated strings, diagnostics off the default screen, search
usable during indexing).

### Phase 8 — Scale, hardening, cross-platform (0.9 beta)

| WP | Work package | Depends | Deliverables |
|---|---|---|---|
| 8.1 | `sdc-m` (1M passages) full budget run on T0/T1; L-scale exploration (ANN only if flat scans miss budget) | 4, 5 | Report; ADR if ANN adopted |
| 8.2 | Soak (72 h watcher churn), crash-injection during commits, integrity checks, idle maintenance (vacuum/compaction) | 3 | Hardening report |
| 8.3 | macOS port (FSEvents, CoreML EP, Vision OCR) and Linux port (inotify, PP-OCR) | 3, 5 | Platform validation |
| 8.4 | Security review: fuzz hours, dependency audit, path handling, CSP, asset loading | 3, 6, 7 | Review record |
| 8.5 | Energy and battery policy tuning (CPU vs NPU) | 5 | Report |

### Phase 9 — Release 1.0

| WP | Work package | Spec | Deliverables |
|---|---|---|---|
| 9.1 | Installers (Windows MSI/NSIS, macOS DMG, Linux AppImage/deb), code signing, reproducible builds, SHA-256 | SPEC-0015 | Signed artifacts |
| 9.2 | Release checklist: budgets, quality gates, reports, licenses, CVEs, notes, manifest published together | SPEC-0015 | Checklist executed |
| 9.3 | User documentation (en/pt): getting started, privacy, troubleshooting | — | Docs |
| 9.4 | **1.0 GA gate**: all locked budgets and Q gates on the T0/T1 matrix, plus the release-unwind size/latency report ([ADR-0032](../adr/0032-release-builds-unwind-for-extraction-isolation.md)) | - | GA report + size/latency report |

### Phase 10 — Visual retrieval (optional pack)

**Goal:** text-to-image and image-to-image search as an optional pack that
never weakens the text engine ([ADR-0023](../adr/0023-multimodal-ready-engine.md)).
Off the 1.0 critical path; the maintainer decides whether it ships in 1.0 or
1.1.

| WP | Work package | Spec | Depends | Deliverables |
|---|---|---|---|---|
| 10.1 | **[human: judgments]** SDC visual slice: photos, screenshots, diagrams and charts, slides, scans with figures; pt/en text queries, cross-language and image-as-query; graded judgments; text categories re-run with the pack on | SPEC-0004 | 1.3, 1.4 | Visual slice + qrels |
| 10.2 | **Visual screening** (Stage 0 + Stage A) over [candidates §14](../benchmarks/candidates.md): license review (Gemma Prohibited Use Policy; Nomic vision license), reference-runtime quality on the visual screening set, XM3600 pt/en, MMEB v2 subsets, ViDoRe; configurations A/B/C | report | 2.2, 10.1 | Screening report; ≤ 4 finalists per configuration |
| 10.3 | Write and accept SPEC-0016: visual-unit selection rules, preprocessing, channel layout, fusion and calibration, image-query API, failure semantics | SPEC-0016 | 2.13, 10.2 | Accepted spec |
| 10.4 | **Bake-off: visual architecture, Stages B + C** on T1 CPU-only: ONNX export of vision graphs with Rust preprocessing parity, quantization per component with cross-modal alignment checks, Matryoshka dims, visual token budget, resolution; V1–V5 and Q8 | report | 10.2, 10.3, 2.12 | Report + ADR "Visual architecture and model" (or "pack not shipped") |
| 10.5 | Visual lane in the indexing pipeline (decode, resize, embed under the governor), visual channel generations, visual retriever, rank fusion or calibration, image queries | SPEC-0016 | 10.4, 3.2, 3.7, 4.7 | Engine support; V1, V2, V4, V5 measured |
| 10.6 | Visual-pack provisioning: asset class, manifest entries, notices, repair | SPEC-0013 | 10.4, 6.2 | Pack installable and removable offline-safe |
| 10.7 | UI: image-search setting, locally generated thumbnails, image-as-query input, modality filter; en/pt strings; both themes | SPEC-0014 | 10.5, 7.3 | UI support |
| 10.8 | **B4 report**: full pipeline with and without the pack at `sdc-s` | — | 10.5–10.7 | Report B4 |

**Exit evidence:** Q8 and V1–V5 met on T1 CPU-only; Q2 holds with the pack
enabled; the visual ADR is accepted. If Q8 fails, the pack does not ship and
the WP-2.13 contracts stay in place for a later attempt.

---

## 8. Benchmark program summary

| Bake-off | WP | Decides |
|---|---|---|
| ORT validation gate (priority zero) | 0.6 | Whether ADR-0019 stands (kill criteria K1–K4) |
| Challenger engines (conditional) | 2.3 | Only for a role where a kill criterion fired |
| Embedding models | 2.6 | Default embedder, dimension, precision |
| Lexical engine and analyzers | 2.7 | FTS5 vs Tantivy; stemming/stopwords |
| Filename index | 2.8 | Instant filename/path structure |
| Vector store and quantization | 2.9 | Flat vs HNSW; f32/int8/binary; rescoring |
| Chunking | 2.10 | Size, overlap, structure, headers |
| OCR screening (Stages 0 + A) | 2.11 | OCR finalists per tier |
| Extractors | 3.4 | Per-format extractors |
| OS change journals | 3.6 | Reconcile accelerators |
| OCR deployment (Stages B + C) | 3.8 | CPU default OCR pack; GPU opt-in pack yes/no |
| Fusion | 4.7 | Fusion function and weights |
| Reranker | 4.8 | Default reranker; CPU vs NPU-only |
| Snippet scorer | 4.10 | Heuristic vs model |
| Learned sparse | 4.11 | Whether a sparse retriever joins |
| NPU providers | 5.2–5.6 | Provider per vendor; native OpenVINO fate |
| Visual screening (Stages 0 + A) | 10.2 | Visual finalists per configuration (A/B/C) |
| Visual architecture (Stages B + C) | 10.4 | Unified vs specialized; visual model; pack shipped or not |

Protocol, datasets, statistics, and the decision rule:
[`../benchmarks/methodology.md`](../benchmarks/methodology.md). Seeds:
[`../benchmarks/candidates.md`](../benchmarks/candidates.md). Each bake-off
starts by refreshing the candidate list.

Every model bake-off runs the same funnel
([methodology §8](../benchmarks/methodology.md)), so decisions come from
numbers and stay fast:

| Stage | What happens | Typical cost |
|---|---|---|
| 0 Paper screen | License, languages, size, published formats and ONNX export path, maintenance; kill ineligible candidates | Hours, no compute |
| A Quality screen | Every survivor in its reference runtime on a fixed `dev` screening set; outputs cached; metrics by `seeky-eval`; keep ≤ 4 finalists per tier | ≤ 1 h compute per candidate; agents in parallel |
| B Deployment bake-off | Finalists exported to ONNX and quantized, on T1 CPU-only (+ NPU/GPU tier); parity, speed, memory, deployment cost (runtime and model bytes, code paths) | ≤ 5 days on reference hardware |
| C Confirmation | Top 1–2 deployment variants on SDC `test` + public sets; decision rule; ADR | ≤ 1 day |

A candidate that needs a second inference engine must beat the best ONNX
Runtime candidate by the predeclared new-engine margin
([methodology §8.6](../benchmarks/methodology.md), ADR-0019).

## 9. Testing strategy

| Layer | Tooling | Where |
|---|---|---|
| Unit | `cargo test` | Every crate |
| Property-based | `proptest` (ranking invariants, fusion, dedupe, chunk stability) | `seeky-search`, `seeky-extract` |
| Golden | Fixed corpus → exact ranked output; snapshot of extraction blocks | `seeky-engine`, `seeky-extract` |
| Integration | Engine lifecycle: add root, index, edit/rename/delete, reconcile, crash recovery | `seeky-engine` |
| Fault injection | Disk full, corrupt assets, killed process mid-commit, provider failure | `seeky-store`, `seeky-provision`, `seeky-infer` |
| Fuzzing | `cargo-fuzz` per extractor and manifest parser | `seeky-extract`, `seeky-provision` |
| Quality smoke | `sdc-smoke` eval gate | CI |
| Microbenchmarks | Benchmark harness for hot paths (fusion, scoring, vector scan, tokenization) | Next to code |
| Hardware | ORT CPU parity in CI; NPU tests on labeled runners/manual | `seeky-infer` |
| Frontend | TypeScript strict, component tests with mocked IPC, locale parity, E2E smoke | `apps/desktop` |

## 10. CI/CD and tooling

- **Every PR:** rustfmt + Prettier (also a pre-commit hook), clippy `-D warnings`, tests (hardware-free), `cargo-deny`,
  TypeScript typecheck/build, locale parity, `sdc-smoke` gate, Windows +
  Linux + macOS compile.
- **Nightly/manual on reference hardware:** full evaluation and perf runs;
  reports committed by the benchmark runner.
- **Release:** signed installers, published manifest and assets, checksums,
  notices.

## 11. Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| No candidate meets CPU latency for reranking | Weaker refined stage | Adaptive budget; NPU-only rerank; distill a small reranker post-1.0; Hybrid stage is already strong |
| Initial semantic indexing too slow on CPU | Poor first-day experience | Two-speed indexing; priorities; small embedders; NPU throughput; lexical-first availability |
| Small golden set → overfitting | False wins | Dev/test split; few ranking parameters; public sets as cross-checks; significance tests |
| Judgment cost | Slow Phase 1 | LLM-drafted judgments verified by a model reviewer (ADR-0026); pooling; prioritize test split |
| Extractor crashes on malformed files | App crash, data loss | Fuzzing, timeouts, panic isolation; worker-process ADR if needed |
| NPU driver/EP fragmentation | Flaky acceleration | Parity-on-load; per-vendor validation; CPU always correct |
| Model license surprises | Asset blocked | License gate before bake-off; registry status; ADR-0022 |
| ONNX Runtime proves inadequate for a role (for example VLM OCR decode speed or export) | Second engine or a weaker model | Priority-zero gate (WP-0.6) with predeclared kill criteria; engine hidden behind `seeky-infer` traits; challenger measured only for the failing role (WP-2.3) |
| OCR transcription model hallucinates text | False matches in the index | Hallucination gate O4; deterministic decoding; OCR provenance per file so a better engine re-OCRs only affected files |
| Quantized variant silently loses quality | Hidden regression | Tolerances versus the same model's reference (methodology §8.4); parity vectors on load |
| Vector-space drift on model change | Wrong results | Index generations; never mix vectors; blue/green promotion |
| SQLite ↔ index-file inconsistency after crash | Corrupt results | Generation markers; idempotent rebuild from SQLite + cache |
| R2 outage | First-run semantic delay | Lexical-first; cached manifest; offline bundle |
| Agent drift from contracts | Rework | Accepted specs only; requirement IDs in tests; reviewer checklist; per-WP status with evidence (§15) |
| A multimodal model is chosen for its image support at the expense of text | Core quality or latency regression | WP-2.6 judges text merit only; image capability is a tie-breaker inside the CI and the text budgets (ADR-0023, methodology §7) |
| Visual pack slows indexing or pollutes text results | Worse core experience | Lowest-priority visual lane; budgets V1, V2, V4; Q8 (b) re-runs every text category with the pack on; rank-based fusion; pack off until the user enables it |

## 12. Rejected options (decision log)

Options discussed in earlier documents that this plan deliberately drops:

| Option | Why rejected |
|---|---|
| GPU-first or WebGPU as preferred backend | Violates CPU-first; GPU is measured per workload (ADR-0016, ADR-0053) |
| Qwen3-Embedding-4B/8B or other GPU-class embedders as product tiers | Far beyond CPU budgets; GPU-only value |
| Different embedding models per hardware tier in one index | Breaks the single-vector-space rule |
| Two or more inference engines in the default product | Multiplies binary size, code paths, and test matrix; ONNX Runtime only (ADR-0019); a second engine only via the runtime-cost rule |
| Open three-way engine bake-off before deciding | Weeks of export and integration work to test unlikely winners; replaced by the WP-0.6 gate |
| Treating a file format (GGUF, ONNX, IR) as a model class | Formats carry encoders and decoders alike; ORT is chosen on measured merits and validated by WP-0.6 |
| Optional answer layer / local LLM | Search-only principle (ADR-0021) |
| LLM query rewriting, HyDE, GraphRAG, RAPTOR, agentic RAG | Generative, slow, unnecessary for file search |
| GPU-class OCR VLMs (for example 7B olmOCR) as product tiers | Beyond any CPU budget; kept as offline quality ceilings |
| Python backend | Retired; Python allowed only in offline tooling |
| Vector database servers (Qdrant, Milvus, pgvector), FAISS | Server processes or heavy deps with no gain at target scale |
| MuPDF, GPL/AGPL/NC components, Jina and Provence models | License gate (ADR-0022) |
| Fixed raw-score fusion (Gety 0.2/0.8) | Brittle across corpora; kept only as a reference baseline |
| Blocking search until provisioning completes | Replaced by lexical-first availability (ADR-0018) |
| Public CLI, REST API, MCP | Out of scope (ADR-0008) |
| Manual Reindex as the answer to offline edits | Replaced by startup reconcile |
| Filename/path inside the embedding input | Would force re-embedding on rename |
| DirectML as the universal accelerator | Maintenance-mode API, GPU-centric, Windows-only |
| "Multimodal-first" as a product principle; a unified multimodal model mandatory | Couples text quality to a secondary capability; a shared space still needs per-modality calibration (ADR-0023) |
| Generated image captions or tags to make images text-searchable | Generative content in the index (ADR-0021) |
| Embedding every document page as an image; late-interaction visual document retrieval as a product tier | CPU indexing cost and index size; OCR plus selective visual units cover the value (ADR-0023) |
| Multimodal reranker; audio and video embeddings | No evidence of gain worth the cost; outside the core user jobs (ADR-0023) |

## 13. Open decisions (resolved by bake-offs or the maintainer)

| Decision | Resolved by |
|---|---|
| Whether ONNX Runtime passes its validation gate (K1–K4) | WP-0.6 (WP-2.3 only if a criterion fires) |
| Default embedding model, dimension, precision | WP-2.6 |
| FTS5 vs Tantivy | WP-2.7 |
| Vector store and quantization | WP-2.9 |
| Reranker default on CPU or NPU-only | WP-4.8 (gate Q6) |
| Exact name, weights availability, and license of the OCRia variant to test; OXR-1.0 and MiniCPM-OCR licenses | **Resolved** (WP-2.11 Stage 0, 2026-11-29): OCRia excluded (custom ineligible), OXR-1.0 excluded (restricted), MiniCPM-OCR Apache-2.0; no default selected |
| CPU default OCR model, OCR default on/off | **Resolved** ([ADR-0049](../adr/0049-cpu-ocr-default-ppocrv6-tiny.md), 2026-11-30): PP-OCRv6 tiny (provisional), on by default |
| GPU opt-in OCR pack (offered or not) | **Resolved** (ADR-0049): none for 1.0; a GPU pack needs a new ADR |
| GPU acceleration in 1.0 | **Resolved** ([ADR-0053](../adr/0053-webgpu-replaces-cuda.md), maintainer, 2026-11-30): opt-in native WebGPU pack, same models, Windows x64/Linux x64/macOS arm64; shipping gate WP-5.11 |
| Native OpenVINO path kept or removed | WP-2.3, WP-5.2 |
| Extraction in-process vs worker process | WP-3.5 fuzz evidence + ADR |
| Windows ML as EP supplier | WP-5.6 |
| Installer formats, signing certificate, manifest key management | SPEC-0015 / SPEC-0013 + maintainer |
| macOS/Linux GA timing | Phase 8 results + maintainer |
| EmbeddingGemma 2 license (Gemma Prohibited Use Policy pass-through) | WP-10.2 Stage 0 (and WP-2.6 if it enters the text bake-off) + maintainer |
| Unified vs specialized visual architecture; visual model; pack shipped or not | WP-10.4 (gate Q8) + maintainer |
| Visual pack in 1.0 or 1.1 | Maintainer, after Phase 8 |

## 14. Definition of Done (any work package)

- Implements an Accepted spec; requirement IDs referenced by tests.
- Crate boundaries respected; no new dependency without license check.
- fmt, clippy, tests, `cargo-deny`, TypeScript build, smoke eval pass.
- Benchmark report attached when quality/performance can change; budgets held.
- ADR written/updated when a default or architectural rule changes.
- User-facing strings localized (en/pt) from Phase 7 on; both themes work.
- No document content, personal paths, or secrets in code, logs, or docs.
- Recorded in the same commit (AGENTS.md §4 step 8): the WP's row in §15.3
  with its evidence, the spec's requirement status, the ADR index, the
  conformance audit rows it closes, and `CHANGELOG.md`.

## 15. Status

This section is the only place that says what is done. Agents read §15.3 to
pick a work package whose dependencies are done (§3.1 step 1), and the commit
that changes a WP's state updates its row in the same commit (§3.1 step 8;
checklist in [AGENTS.md §4](../../AGENTS.md#4-how-to-work-the-sdd--bmdd-loop)
step 8). The §7 tables define work packages and never carry status.

### 15.1 Status values

| Status | Meaning | Required in Evidence / Notes |
|---|---|---|
| Not started | Nothing merged on `main` | — |
| In progress | Some deliverables merged on `main`, others open | Notes: what is done and what remains, precise enough for the next session to resume |
| Blocked | Cannot proceed | Notes: the blocker and who removes it (maintainer, hardware, another WP) |
| Done | Every deliverable merged and the WP's evidence committed | Evidence: spec and version, test or report paths, ADR. Commits are found with `git log --grep "WP-x.y"` (commit trailer, AGENTS.md §9) |
| Not triggered | Conditional WP whose condition did not occur (for example WP-2.3) | Evidence: the report or ADR showing the condition did not fire |
| Cancelled | Superseded by an accepted ADR or a plan revision before delivery; never implemented | Evidence: the ADR that cancelled it |
| Deferred (post-1.0) | Moved past the 1.0 release by an ADR; may be delivered later | Evidence: the ADR that deferred it and the release it moved to |
| Dropped | Removed from scope | Evidence: the ADR or plan revision that removed it |

Rules:

1. A WP is **Done** only when all its deliverables (§7) are merged; partial
   delivery is **In progress** with the remainder in Notes.
2. A phase is **Done** when every WP is Done, Not triggered, Cancelled,
   Deferred (post-1.0), or Dropped and the phase's exit evidence (§7) is
   committed; the phase row in §15.2 then links that evidence.
3. Adding, splitting, or removing a WP in §7 adds, splits, or removes its row
   in §15.3 in the same commit.
4. Changes outside any WP (bug fixes, refactors, docs, tooling) get no row;
   they are recorded in `CHANGELOG.md` and, when they close a finding, in the
   [conformance audit](../validation/poc-conformance-audit.md).
5. Only Not started and In progress are work to start; the other values end a
   WP and `tools/plan-status` reports them apart.

### 15.2 Milestones and phases

One row per phase, in order; §15.3 is the status of every work package and the
only place a work package's record lives. A phase is Done when every work
package is Done, Not triggered, Cancelled, Deferred (post-1.0), or Dropped and
the phase's exit evidence is committed (§15.1 rule 2).

| Phase | Status | Notes |
|---|---|---|
| M0 Runnable PoC | Done | 0.1.0 |
| M1 Live incremental index | Done | 0.1.0 |
| Phase 0 | Done | WP-0.1 to WP-0.5 done (WP-0.4 after H4 approval on 2026-11-27); gate H3 (T1-emulated profile: CPUs 0–7, 12 GiB Job Object, High Performance) approved 2026-11-27; WP-0.6 K1–K4 gate report committed (K1 embedder/reranker and K3 fire, K4 does not; OCR passes on the isolated O2 reading chosen at H5); WP-0.6 done after H5 (2026-11-27): ADR-0019 stands for embedders and OCR, the reranker budget goes to ADR-0027 (Accepted 2026-11-27). Pre-flight fixes done outside any WP: fmt, clippy `-D warnings`, `hw-tests` feature, HTML fix, Auto is CPU-only until the NPU is validated ([conformance audit](../validation/poc-conformance-audit.md)). SPEC-0001 and SPEC-0002 v1 Implemented. Existing-index reopen, PDF launch, and Python reveal passed in the [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md) (2026-12-01). |
| Phase 1 | In progress | WP-1.1 to WP-1.6 Done ([SPEC-0003](../specs/SPEC-0003-evaluation-harness.md), [SPEC-0004](../specs/SPEC-0004-sdc-and-judgments.md), `seeky-bench`, the workload suite); budgets locked by [ADR-0040](../adr/0040-locked-budgets-v1.md). WP-1.7 In progress: the `sdc-v2` dev baseline is committed and `sdc-v2` is published; the D-0151 `sdc-v3` dev-pool refresh is running and the timed `sdc-m` run moved to WP-8.1. WP-1.8 In progress: the smoke gate is active and green on real PRs; making it a required check is the maintainer's (D-0013). |
| Phase 2 | In progress | WP-2.1, 2.2, 2.4, 2.5, 2.6, 2.7, 2.8, 2.11, 2.12, 2.13 Done: the store and index traits v2, the model manifest and ORT adapter, the embedding bake-off with [ADR-0043](../adr/0043-default-text-embedding-model.md) and the 1.0 stack confirmed on `dev` by [ADR-0048](../adr/0048-1-0-default-stack-confirmed-on-dev.md), the lexical and filename bake-offs ([ADR-0030](../adr/0030-lexical-engine-and-analyzer.md), [ADR-0031](../adr/0031-filename-index.md), both Accepted), the CPU OCR finalists, and the B1 report. WP-2.3 Not triggered (for the reranker it waits on WP-4.8 S6). WP-2.9 and WP-2.10 In progress: their Stage B/C and the BM25 tuning are measurements. Exit needs S1/S2 at `sdc-s` on T1 with the deployed embedder. |
| Phase 3 | In progress | WP-3.3 and WP-3.6 Done ([ADR-0044](../adr/0044-structured-extraction-by-default.md), the I4 reconcile report). WP-3.9 Done: language-aware lexical indexing with `AnalyzerRouting`; its `sdc-v2`/`mldr-pt` rerun is a measurement in §16. WP-3.1, 3.2, 3.4, 3.5, 3.7, 3.8 In progress: the OCR slices 3 to 5 (audit U1), the `sdc-s` reruns with the deployed embedder (U8), and the B2 report. |
| Phase 4 | In progress | WP-4.1, 4.4, 4.5, 4.7, 4.9, 4.10 Done: the stage pipeline with its invariants, hydration, the filename signal, dedupe, [ADR-0051](../adr/0051-progressive-ranking-default.md) (MMR off), and the identifier repair (+11.48 points on `dev`). WP-4.2 In progress: the engine does not yet supply the query environment (audit B2). WP-4.3, 4.6, 4.8 In progress (S1–S6 at `sdc-m`, BM25 tuning, the reranker decision). WP-4.11 gated. WP-4.12 (B3) Not started. |
| Phase 5 | In progress | WP-5.1 and WP-5.7 Done. WP-5.2 to 5.6 Deferred (post-1.0, [ADR-0038](../adr/0038-release-1-0-cpu-only-npu-deferred.md)); WP-5.8 and 5.9 Cancelled by [ADR-0053](../adr/0053-webgpu-replaces-cuda.md). WP-5.10 In progress: the WebGPU provider works and the parity report is committed, but SPEC-0012 R39 to R45 stay Open until their eight named tests exist (audit B5). WP-5.11 Not started: the gate report needs WP-6.8 and this workstation's GPU. |
| Phase 6 | In progress | WP-6.3, 6.4, 6.5 Done. WP-6.1, 6.2, 6.8 In progress: the release asset path (the ONNX Runtime 1.32 runtime asset, first-run default-set wiring, R22, R43; audit B1) and the first publish, which is the maintainer's. WP-6.7 Cancelled (ADR-0053). WP-6.6 Not started: clean-machine validation needs the maintainer's VMs. |
| Phase 7 | In progress | WP-7.1 and WP-7.2 Done ([SPEC-0014](../specs/SPEC-0014-desktop-experience.md)). WP-7.3 to 7.9 have their code merged and wait on their §6.4 manual matrices, which the [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md) records in part (WP-7.4 and WP-7.7 still owe checks). WP-7.10 needs its shell commands and History view (audit U2); WP-7.12 is partial (the background-indexing switch and byte progress); WP-7.11 Cancelled (ADR-0053). |
| Phase 8 | In progress | WP-8.2 and WP-8.4 In progress (the wall-clock soak and the fuzz budget). WP-8.1, 8.3, 8.5 Not started: the `sdc-m` budget run, the macOS/Linux ports, and the energy policy. |
| Phase 9 | In progress | WP-9.3 Done (the user guides). WP-9.1, 9.2, 9.4 In progress: bundled artifacts measured, the checklist tool committed, and the release run, signing, and the two platform decisions still open. |
| Phase 10 | Not started | Optional visual pack ([ADR-0023](../adr/0023-multimodal-ready-engine.md)); off the 1.0 path. |

### 15.3 Work packages

| WP | Status | Evidence | Notes |
|---|---|---|---|
| 0.1 | Done | [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md) v0.1 (R1–R12, R14–R17); root `Cargo.toml`, `rust-toolchain.toml`, `clippy.toml`, `deny.toml`, `crates/seeky-*` stubs, `apps/desktop`; commits: `git log --grep "WP-0.1"` | R13 completes when WP-0.2/WP-0.3 remove the PoC's heavy dependencies from the shell; R18 lands with WP-0.2 |
| 0.2 | Done | [SPEC-0002](../specs/SPEC-0002-engine-api.md) v0.2 (R2–R4, R9–R16); [SPEC-0001](../specs/SPEC-0001-workspace-and-crate-boundaries.md) v0.1 (R13, R18); engine crates `crates/seeky-{core,extract,infer,store,search,engine}`, thin `apps/desktop/src-tauri` shell; golden snapshots `crates/seeky-engine/tests/golden/`; [PR #4](https://github.com/bgeneto/seeky/pull/4); commits: `git log --grep "WP-0.2"` | WP-0.3 still owns `open_document`, the open allowlist, R1/R6 shell halves, and R5/R7/R8; existing-index reopen passed in the [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md) |
| 0.3 | Done | [SPEC-0002](../specs/SPEC-0002-engine-api.md) v0.2 (R1, R5–R8); thin `apps/desktop/src-tauri` shell; `open_document` resolves IDs through `Engine::document_path`, opens the §5.4 allowlist, reveals source/unknown types, and rejects unknown/stale IDs before any OS action; `deny.toml` heavy wrappers no longer list `seeky-desktop`; tests `open_allowlist_reveals_code_and_unknown_types`, `unknown_document_path_opens_nothing`, `missing_document_path_is_rejected`; [PR #6](https://github.com/bgeneto/seeky/pull/6) | CSP remains WP-7.9; source indexing opt-in remains WP-3.4/WP-7.6; PDF launch, Python reveal, and existing-index reopen passed in the [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md) |
| 0.4 | Done | `.github/workflows/ci.yml` (`format`, `lint`, `test`, `deny`, `web`, `compile`), `.githooks/pre-commit`, `deny.toml`; [PR #1](https://github.com/bgeneto/seeky/pull/1) CI and local AGENTS §5 checks | Done: rustfmt + Prettier, clippy `-D warnings` with and without `hw-tests`, hardware-free tests on Windows/Linux, cargo-deny bans/licenses/advisories/sources, TypeScript build, and Windows/Linux/macOS compile jobs. H4: the maintainer approved the disclosed license exceptions and the temporary advisory ignores on 2026-11-27 (`deny.toml`); each ignore is still removed when its `cargo update` lands |
| 0.5 | Done | `AGENTS.md`, `CLAUDE.md`, `docs/adr/_template.md`, `docs/specs/_template.md`, `docs/benchmarks/_report-template.md`, `.github/pull_request_template.md` | Repository reorganization |
| 0.6 | Done | Gate report [`benchmarks/results/2026-11-27-ort-gate/summary.md`](../benchmarks/results/2026-11-27-ort-gate/summary.md) with `summary-data.json` and sanitized `raw-results/`, under the committed preregistration (amendments 1–4) on the H3 T1-emulated profile; `tools/model-export` (gate tooling from [PR #16](https://github.com/bgeneto/seeky/pull/16), then NPU, OCR-memory, K4 and raw-path fixes; 115 Python tests). Verdicts: K1 fires for the embedder (e5 fp32 32.3 passages/s, Granite 12.3) and the reranker (gte fp32 depth-50 p95 9.93 s vs 250 ms); K1 OCR fires on the gate-process O2 figure (1.17 GB) but PP-OCRv6 tiny passes O1–O3 on the isolated O2 probe (0.43 GB); Florence is out of the CPU tier (no K1); K3 fires (fp32 reaches the NPU, pooled cosine 0.908; QDQ crashes the NPU compiler); K4 does not fire (models alone 1.69 GB exceed D2); K2 deferred. Supplementary Bekko/gety embedders meet the embedder targets; hs-rerank-1 misses the reranker target by 20×. Gate H5 (maintainer, 2026-11-27): the isolated O2 reading decides, so OCR passes; ADR-0019 stands for the embedder role (compact models in the WP-2.2 bake-off); the reranker budget is revisited in [ADR-0027](../adr/0027-progressive-reranking-budget.md) (Accepted 2026-11-27: progressive reranking, S6 ≤ 1.5 s p95) instead of WP-2.3 | WP-2.3 not triggered for embedders or OCR; for the reranker it starts only if no ORT candidate meets S6 in WP-4.8 |
| 1.1 | Done | [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) v0.1 (R1–R14); `crates/seeky-eval/` (BEIR and SDC loaders, graded judgments, document and passage nDCG/MRR/Recall/Success, duplicate and diversity metrics, seeded paired randomization/bootstrap with Holm adjustment, versioned JSON and Markdown reports); reference fixtures `crates/seeky-eval/tests/fixtures/`; [PR #8](https://github.com/bgeneto/seeky/pull/8); commits: `git log --grep "WP-1.1"` | R15–R22, R32 remain with WP-1.2; R23–R24 with WP-1.5; R25–R28 with WP-1.6; R29–R31 with WP-1.8 |
| 1.2 | Done | [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R15–R22 and R32; [SPEC-0002](../specs/SPEC-0002-engine-api.md) v1.1 R17–R25; engine evaluation API in `seeky-core/search/engine/store/infer`, `tools/seeky-bench/`, 36 bench tests, 35 engine evaluation tests, and a hermetic BEIR index→eval reproduction; [PR #14](https://github.com/bgeneto/seeky/pull/14) ; the SDC loader reads `query_file_sha256` by split name and `eval` builds the passage run only when retrieved files hold exactly the canonical text (SPEC-0003 §5.1), so the published `sdc-smoke-v1` evaluates end to end, document metrics only, on rendered SDC files ([PR #26](https://github.com/bgeneto/seeky/pull/26)); the real `sdc-smoke` dev report at clean `b1a61b4` in [`benchmarks/results/2026-11-29-smoke-eval/report.md`](../benchmarks/results/2026-11-29-smoke-eval/report.md) (lexical CI config, 40 queries, macro nDCG@10 0.267780 in that checkout, byte-identical same-checkout repeat), [PR #52](https://github.com/bgeneto/seeky/pull/52) | Passage metrics on rendered SDC files need a block-locator mapping (a SPEC-0003 revision); the lexical smoke index holds 93 of 180 documents because lexical mode disables PDFium and four formats are outside the allowlist (reported, not changed; decision log D-0018); absolute numbers are checkout-name dependent (D-0006; CI macro 0.272380 for the same engine); the `perf` suite is WP-1.6 (Done). `compare` now refuses two runs whose `system.config_hash` values differ, naming both hashes, unless `--allow-config-change ADR-NNNN` records an intentional re-baseline (`compare_refuses_runs_with_different_config_hashes`). |
| 1.3 | Done | [SPEC-0004](../specs/SPEC-0004-sdc-corpus-and-judgments.md) R1–R14; `tools/sdc-generator/` (stdlib-only Python 3.12+), `bench/corpora/sdc/`, committed `sdc-smoke` with corpus hash `365511dd…`, 104 generator tests and real-engine renderer round trips; full-scale `sdc-s` built and verified with 10,000 rendered files, 109,689 passages, 112.5 MB, and corpus hash `1d65b8ff…`; [PR #7](https://github.com/bgeneto/seeky/pull/7), [PR #10](https://github.com/bgeneto/seeky/pull/10) | External public-domain/CC-BY sources are optional in v1 (synthetic sources satisfy R6) and need maintainer license review before they are pinned; `sdc-m` is validated at reduced scale; JPEG scans and four future extractors remain deferred |
| 1.4 | Done | [SPEC-0004](../specs/SPEC-0004-sdc-corpus-and-judgments.md) 0.3 R15–R22 and R25; `tools/qrels-drafter/` (stdlib-only Python 3.12, offline templates plus the pinned Qwen3-0.6B GGUF through llama.cpp) and `bench/qrels/sdc/drafts/sdc-v1/` with 732 draft queries (366 dev / 366 test), 2,572 document and 2,572 passage judgments, and 0 pools; the `--smoke` mode and `bench/qrels/sdc/drafts/sdc-smoke-v1/` with 45 dev-only draft queries (5 per category, 144 document and 144 passage judgments, no test split); 46 tool tests, language/copy audit at 0 failures, `judgments validate --allow-draft` on both corpora (`1d65b8ff…` and `365511dd…`), and a committed bake-off (`bakeoff-2026-11-27.json`); [PR #20](https://github.com/bgeneto/seeky/pull/20); commits: `git log --grep "WP-1.4"` Smoke H6 first pass (2026-11-27): the drafter fixes for the pre-screen defects (`9c34ba6`), a regenerated `sdc-smoke-v1` (`9948932`), and a prompt-v1 review by `llm:claude-opus-5-5@claude-opus-5-5` in `bench/qrels/sdc/reviews/sdc-smoke-v1.claude-opus-5-5.prompt-v1.jsonl`: 20 accept, 15 fix_grades, 9 reject, 1 fix_query; 35 queries verified, 10 LLM-drafted queries rejected, 49 document and 49 passage judgments are the reviewer's own drafts ; ten more queries (q46–q55: 3 conceptual, 3 cross_language, 4 exploratory) with 106 document and 129 passage judgments drafted by `llm:claude-opus-5-5@claude-opus-5-5` under [`query-drafting-brief.md`](../benchmarks/query-drafting-brief.md) v1 (2026-11-28). Smoke second pass (2026-11-28, [PR #26](https://github.com/bgeneto/seeky/pull/26)): `llm:google-neon@google-neon-2026-11-28` accepted all 25 open queries (the 15 fix_grades and q46–q55) in `bench/qrels/sdc/reviews/sdc-smoke-v1.google-neon.prompt-v1.jsonl`; `sdc-smoke-v1` is frozen and published at `bench/qrels/sdc/sdc-smoke-v1/` (45 dev queries, 5 per category; 246 document and 269 passage judgments; `judgment-set.json` SHA-256 `524300c7…`), SPEC-0004-R26 met. Full `sdc-v1` first H6 pass (2026-11-28, [PR #28](https://github.com/bgeneto/seeky/pull/28)): a `qrels-drafter` phrase-lookup speedup (`b649af7`), a regenerated `sdc-v1` with the review fixes (`945f6cd`), and a prompt-v1 review of all 732 queries by `llm:google-neon@google-neon-2026-11-28` (SPEC-0004 0.6 date revision) in `bench/qrels/sdc/reviews/sdc-v1.google-neon.prompt-v1.jsonl`: 228 accept, 177 fix_grades, 107 fix_query, 220 reject; 405 queries verified (204 dev / 201 test), 327 rejected; 2,066 document and 2,312 passage judgments are the reviewer's own drafts; 88 `known_item` rewrites are logged, not applied. Below the 30-per-category-per-split minimum: `known_item` (0), `needle_in_haystack` (15/13), `conceptual` (14/15), `cross_language` (7/10), `exploratory` (7/4) | C1–C2 done (2026-11-28, `qrels-drafter` 0.2.0): the judge honors every `mixed_semantic_metadata` filter, grades every filter-passing title-head match 3, a filter-violating duplicate 0, and a superseded version 2, reproducing the reviewer's grades on all 84 queries (so those reviewed records are kept); `known_item` titles shared by other documents carry the anchor's unique reference code, and `redraft` appended 88 single-target `known_item` drafts (`q-sdc-v1-000733`–`000820`, 44 dev / 44 test) while the 88 rejected originals stay as the review trail. C3 done (2026-11-28, maintainer decision): profile `needle_mode: per_document` (SPEC-0004 0.7) gives every `sdc-s`/`sdc-m` long report its own needle code; `sdc-s` rebuilt with the same IDs (85 long-report documents and 85 needle passages changed, corpus hash `3dbc2e22…`; `sdc-smoke` unchanged); `qrels-drafter retarget` moved `sdc-v1` to it (6,478 document and 170 passage rows; the 28 verified needles keep exactly the same holders), and `redraft --unique-needles` appended 80 single-target needles (`q-sdc-v1-000821`–`000900`, 40 dev / 40 test, 73 report families), lexically easy because the code is the only per-report word. C4 done (2026-11-28, ADR-0028): `llm:claude-opus-5-5@claude-opus-5-5` drafted 155 semantic replacements under [`query-drafting-brief.md`](../benchmarks/query-drafting-brief.md) v1 (`q-sdc-v1-000901`–`001055`: 22 conceptual/en, 23 conceptual/pt, 51 cross_language, 30 exploratory/en, 29 exploratory/pt) with exhaustive discovery over every target-language passage of `sdc-s` (35,859 document and 49,892 passage judgments, every duplicate and version sibling judged, explicit grade-0 confusers); all stay `draft` until a model other than Opus verifies them. The same model reviewed the 168 tool drafts with prompt v1 (`bench/qrels/sdc/reviews/sdc-v1.claude-opus-5-5.prompt-v1.jsonl`): 160 accept, 8 reject (7 `find `-prefixed needle duplicates and one needle cut inside its code). `qrels-drafter resplit` re-pairs dev/test over the non-rejected queries exactly as `freeze-split` checks: 720 queries (360 dev / 360 test), every category at 34–54 per split, and `freeze-split` passes on a copy with the drafts marked verified. `qrels-drafter apply-review` applies a reviewer's prompt-v1 log (85,906 records in under 2 s on `sdc-v1`) and refuses self-verification. Second H6 pass done (2026-11-28): `llm:deepseek-flash@2026-11-28` reviewed every open draft in `bench/qrels/sdc/reviews/sdc-v1.deepseek-flash.prompt-v1.jsonl` (155 Opus queries: 149 accept, 6 fix_grades that grade the xlsx step and line-item tables of four exploratory queries 3 and of two network queries 2; the 177 google-neon judgment sets: all accepted); `llm:claude-opus-5-5@claude-opus-5-5` accepted its 1,021 changed records (`sdc-v1.claude-opus-5-5.deepseek-fixes.prompt-v1.jsonl`). No record is `draft`; `resplit` moved nothing, and `judgments freeze-split` froze `sdc-v1` (`state: split_frozen`, 720 queries, 360 dev / 360 test, 48,685 document and 63,560 passage judgments). Published (2026-11-28, SPEC-0004 0.8 maintainer decision): `test_pool_system_ids` declares the B0 panel `b0-poc-cpu` and `b0-poc-lexical`, and `judgments publish` wrote `bench/qrels/sdc/sdc-v1/` (state `frozen`, `test_exposure: unexposed`, 720 queries, 42,052 document and 56,927 passage judgments, empty pools; `judgment-set.json` SHA-256 `64ae5c25…`); strict `judgments validate` passes and `seeky-eval` loads both splits in both configurations. The depth-20 pool of the panel is not in `sdc-v1`: WP-1.7 reports its unjudged top-20 rate, and the top-up ships as `sdc-v2` (`supersedes: sdc-v1`) before any test-split gate decision. R24 (pooling) moves to WP-1.7 and R27 to the `sdc-m` work; R23 applies at the first test exposure |
| 1.5 | Done | [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R23–R24; `tools/dataset-fetch/` (stdlib-only Python 3.12, streaming corpus writer/hasher, 59 tool tests) and `bench/datasets/` pinning 11 public datasets (`beir-scifact`, `beir-nfcorpus`, `beir-fiqa`, `mldr-pt` with `files_root`; `beir-trec-covid`, `mldr-en`, `mmarco-pt`, `mmarco-pt-en`, `mmarco-en-pt`, `miracl-es`, `quati-pt` in Stage A `files_root: null` mode), offline `verify` on all 11, and real `seeky-eval` BEIR-loader parity; [PR #11](https://github.com/bgeneto/seeky/pull/11), [PR #25](https://github.com/bgeneto/seeky/pull/25); commits: `git log --grep "WP-1.5"` | Single-split upstream sources (`mmarco-*`, `miracl-*`, `quati-pt`, `beir-trec-covid`) use deterministic 50/50 SHA-256 carve-outs without tuning; TREC-COVID's two `-1` non-relevant grades map to `0` (recorded in lock); `miracl-{fr,de,en}` recipes are also implemented and ready to pin on demand |
| 1.6 | Done | [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R25–R28 (v0.2); `tools/seeky-bench/src/perf.rs` and `src/perf/` (search, embedding, indexing/time-to-searchable, interference, resources, startup suites; tier/quiet-window/eligibility); `crates/seeky-eval` §4.10 performance shape (`query_embedding {batch, samples, latency_ms}`, optional RSS, `warnings`); 13 perf acceptance tests in `tools/seeky-bench/tests/perf.rs` plus unit tests; SPEC-0001 §5.3 windows-sys exemption; [PR #18](https://github.com/bgeneto/seeky/pull/18); commits: `git log --grep "WP-1.6"` | Real T1/T1-emulated numbers are WP-1.7. Extraction and embedding throughput share one timed pass until the engine exposes indexing stage timings |
| 1.7 | In progress | Gate H3 approved 2026-11-27 (`T1-emulated`: logical CPUs `0-7`, `12 GiB` Windows Job Object memory cap, AC / High Performance); `seeky-bench index` validates SDC manifests without frozen qrels and `seeky-bench perf --queries-file` loads strictly `split == "dev"` queries (`tools/seeky-bench/src/corpus.rs`, `perf.rs`, `tests/perf.rs`: `perf_queries_file_runs_sdc_without_frozen_qrels`, `perf_queries_file_rejects_test_only_or_test_named_files`); launcher `tools/seeky-bench/scripts/run-t1-emulated.ps1`, B0 configs `tools/seeky-bench/configs/b0-poc-{cpu,lexical}.json`, and runbook `docs/benchmarks/wp17-perf-runbook.md`; [PR #24](https://github.com/bgeneto/seeky/pull/24); commits: `git log --grep "WP-1.7"` | Perf half done ([`2026-11-30-baseline-b0/report.md`](../benchmarks/results/2026-11-30-baseline-b0/report.md)): T1-emulated quiet-window runs on `sdc-s` at `2cd9f68` for the lexical and dense configs (50 dev queries x 30 repetitions, all suites), with `quiet_window.verified` and `qualifies_for_budget` true; the as-built extractor indexes 5,589/9,000 documents (5,829 chunks), so this is a supported-subset baseline, not `sdc-m`. Dense search p95 42.4 ms, embedding p95 1.17 ms, 53.0 passages/s; S5 1.30 lexical and 1.48 dense; R1 750 MB and R4 7.77 GB/1M (index-only) are misses; the R6 26.6 s cold start was fixed after B0 by the per-kind 16-record load check (2.01 s median, D-0102). Quality half recorded ([`quality-dev.md`](../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md)): PoC 0.2432 vs BM25-only 0.2264 weighted nDCG@10 on 322 dev queries, +1.67 points [-2.11, +5.31] = a tie; 81.9-89.4 % of top-20 results are unjudged; the date-filtered category was structurally unanswerable before the generator mtime fix (D-0095, PR #98). The dense-only and filename-only variants ran through the new ranking-config path ([PR #99](https://github.com/bgeneto/seeky/pull/99)): dense-only 0.2195 (tie with BM25, inconclusive vs PoC, +19.69 cross-lingual) and filename-only 0.0147 (not viable); Gety 0.2/0.8 is not expressible in the closed fusion set and was not faked (D-0096). The schema-2 rebuild also exposed an index-provenance gap (D-0100). Remaining: a deeper dev judgment pool for a decisive Q1, a full-coverage re-run after WP-3.4 wiring, and a pinned/content-addressed B0 tree. The SDC mtime fix ([PR #98](https://github.com/bgeneto/seeky/pull/98)) makes the date-filtered category measurable (0.0000 -> 0.4243/0.4177; 18/42 still blocked on WP-3.4), and the re-run exposed checkout-path tie instability through `doc_id` (D-0099): tie-heavy deltas are not stable until identity/tie-break and slice-level CIs land. Budgets are locked v1 by [ADR-0040](../adr/0040-locked-budgets-v1.md). The sdc-v2 pipeline is live: the per-query review tool merged ([PR #105](https://github.com/bgeneto/seeky/pull/105)) and the third-family adjudicator merged ([PR #108](https://github.com/bgeneto/seeky/pull/108)), the dev draft runs with the 16-request cap (D-0107/D-0108), the assembler/prepare-review merged ([PR #106](https://github.com/bgeneto/seeky/pull/106)), and the R24 validators/named tests merged ([PR #107](https://github.com/bgeneto/seeky/pull/107)). `sdc-v2` is **published**: 264 dev / 360 test queries, 38,118 document and 49,710 passage judgments, `pool_unjudged: 0`, strict `judgments validate` passes; 96 dev queries could not be represented and are excluded with reasons (D-0133), and 2,313 pairs were completed by the reviewer-implicit rules (D-0134). R24 is Implemented. The B0 re-baseline on `sdc-v2` dev is committed ([`results/2026-11-30-sdc-v2-b0/report.md`](../benchmarks/results/2026-11-30-sdc-v2-b0/report.md)): PoC hybrid 34.19 vs BM25-only 28.98 weighted nDCG@10 (**+5.20** points [+2.18, +8.39]) and dense-only 33.34 (+4.36 [+0.05, +8.82] vs BM25, -0.84 against PoC = a tie), on 226 evaluated dev queries (38 `code_enabled` queries outside the default, 18 filtered queries with no result, the WP-3.4 metadata gap); unjudged top-20 is 0.00-0.33 % against 82-89 % on `sdc-v1`. Q2 flags: `exact_identifier` -4.03 for PoC vs BM25, `known_item` -8.03 and `needle_in_haystack` -8.88 for dense-only; Q3 is not met (Recall@100 60.7-72.5 % on the three coverage slices). The timed `sdc-m` run that this row still listed moved to WP-8.1 (audit C-P12); what remains here is the D-0151 `sdc-v3` dev-pool refresh, after which WP-1.7 closes. The `test` pool is **not on the 1.0 path**: [ADR-0047](../adr/0047-release-1-0-decides-on-dev.md) makes the full `dev` split the deciding dataset and keeps `test` sealed, so D-0135/D-0136 are superseded and every report states that it has no held-out confirmation. `sdc-m` is generated and verified deterministically for the PERF QUEUE: 100,000 documents / 1,000,000 passages, corpus hash `cdd269a343179ee29cba7d09aef1a0cef44336fd80b363eabdd5ff6b6c8f0294`. |
| 1.8 | In progress | [SPEC-0003](../specs/SPEC-0003-evaluation-harness.md) R29–R31 implemented: `tools/seeky-bench/src/smoke_gate.rs` (typed gate reasons, R30 provenance, R31 run invariants and repeat determinism, ADR-gated `--allow-config-change <ADR-NNNN>` re-baseline override), `compare --gate wp1.8` writes a `smoke_gate` report; tests `tools/seeky-bench/tests/wp18_gate.rs` (synthetic verified `sdc-smoke` fixture); dormant job `.github/workflows/smoke-gate.yml` (pinned Linux x64 PDFium `chromium/8179` with SHA-256 + cache, OCR absent until WP-3.8, `smoke-rebaseline` PR/dispatch path); runbook `docs/benchmarks/smoke-gate-activation.md`; [PR #22](https://github.com/bgeneto/seeky/pull/22), [PR #23](https://github.com/bgeneto/seeky/pull/23); commits: `git log --grep "WP-1.8"` | The `smoke-rebaseline` label exists and the check is green on real PRs (#43, #44, #47); the activation record is in the runbook §4. Remaining: make the job a required check, deferred to the maintainer as a repository-policy change (D-0013). Observed: lexical mode disables PDFium, so the job skips all 17 PDFs and indexes 93 of 180 documents; whether to add a lexical-with-extraction mode or document the gate as PDF-free is open (WP-1.2 report §3, D-0018) |
| 2.1 | Done | [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) v1.0 R1–R19; `crates/seeky-core/src/infer.rs` (manifest types, `TextEmbedder`/`CrossEncoderReranker`/`SparseEncoder`/`OcrTranscriber`, `InferError`/`InferEvent`, `CancelToken`, `ActiveModelDescriptor`, `SpaceRecipe`); `crates/seeky-infer` v2 (fail-closed manifest loader/validator, SHA-256 asset checks, tokenizer/prompt/pooling/truncation/normalization, separate query/latency and indexing/throughput session pools, bounded length-sorted batching, governor hints, progressive reranker, sparse encoder, deterministic greedy OCR transcriber, parity-on-load with CPU fallback, static buckets, privacy-safe spans; `inference.rs` deleted); `seeky-search`/`seeky-engine` consume the traits and the `SEEKY_MODEL_DIR`/`SEEKY_ORT_LIB` dev overrides; the R1–R19 named tests plus `golden_hybrid_cpu` (`hw-tests`, 1e-6) and unchanged `golden_lexical`; [PR #35](https://github.com/bgeneto/seeky/pull/35); commits: `git log --grep "WP-2.1"` | R6/§6.3 inspection: zero `unsafe`, `set_var`, and `ai.gety` in `crates/seeky-infer/src` and `cargo tree -p seeky-core` is `serde`+`thiserror` only. Native OpenVINO and CUDA were deleted rather than gated ([decision log](decision-log.md) D-0004); WP-5.2 may re-add a clean wrapper. OCR parity-on-load follows WP-3.8 when an OCR model is deployed; sparse `min_weight`/`top_k` stay at their defaults until a manifest field is added (WP-4.11). The unused OpenVINO `deny.toml` wrappers are removed. Parity verification now applies to the selected variant only: an undeployed GPU variant listed first no longer blocks a CPU load (`loader_verifies_only_the_selected_variant`). |
| 2.2 | Done | [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) v1.0 R24–R30; `tools/model-export/` v2 (`export`, `quantize`, `parity`, `emit-manifest`, `screen`) with the external-workspace guard, offline stages, exit-124 timeout, static-bucket export, quantization matrix, dev-only calibration, parity groups, isolated NPU probes, deterministic `model.json`/`parity.jsonl`, and a hash-keyed Stage A cache writing canonical TREC runs; `tools/seeky-bench/src/bakeoff.rs` and `tests/bakeoff.rs` (Stages A–C: Pareto frontier, §8.5 deployment-cost table, budget checks, Engine deploy/confirm, confirmation + exposure ledger, SPEC-0003-R21 guard); R28's cross-language contract `emitted_manifest_loads_in_seeky_infer` on a 5 KB synthetic emitted manifest (hardware-free descriptor test plus `hw-tests` parity-on-load and embeddings); 137 Python tests; [PR #34](https://github.com/bgeneto/seeky/pull/34), [PR #36](https://github.com/bgeneto/seeky/pull/36); commits: `git log --grep "WP-2.2"` | R24–R30 Implemented, not Verified: no model is selected and no bake-off result is claimed. Stage B/C semantics are in the [decision log](decision-log.md) D-0005 (one declared system per confirmation, document-run scoring, nearest-rank p95 marked not budget-eligible below the sample minimum) and the SDC Stage A interchange in D-0003. Accelerator provider metadata waits on WP-2.13/Phase 5. |
| 2.3 | Not triggered | — | Conditional: not triggered for embedders or OCR (H5, 2026-11-27); for the reranker, triggered only if no ORT candidate meets S6 at ≥ 10 pairs in WP-4.8 (ADR-0027) |
| 2.4 | Done | [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) v0.2 R1–R19; `crates/seeky-core/src/storage.rs` (IDs, `Modality`/`ChannelId`/`SpaceRecipe`/`GenerationRecipe`, `StoreError`/`IndexError`, events) re-exporting the WP-2.1 types; `crates/seeky-store` (schema v2 DDL with `PRAGMA user_version`, forward `IMMEDIATE` migrations, PoC v1→v2 migration dropping the unknown-space vectors, single writer actor with unit/time batching, WAL reader pool and pinned snapshots, `storage_report`, disk-full pause/resume, corrupt-database quarantine, external-instance outbox replay, invalid-instance detection, generation/channel/embedding-cache/`jobs`/`models` skeletons, privacy-safe typed errors and spans); `seeky-engine`/`seeky-search` read and write only through the store; tests `crates/seeky-store/tests/{schema,migration,storage,writer,instances,crash}.rs` with the frozen `poc-v1.sql` fixture, 45 store tests and the named R1–R19 tests including `writer_api_takes_prepared_data_only`; [PR #37](https://github.com/bgeneto/seeky/pull/37); commits: `git log --grep "WP-2.4"` | R20–R24 (index traits and the PoC `SearchStore` removal) are WP-2.5; R25–R30 are WP-2.13; R31–R40 are WP-3.7. The as-built lexical/filename behavior and goldens are unchanged; no requirement is Verified (no benchmark report). The hermetic `index_and_search_roundtrip` corpus fix is test isolation, not product behavior. The WP-1.8 smoke gate passes after restoring the PoC whole-second filename order (`filename_channel_orders_by_whole_seconds_like_the_poc`) and committing a lone writer command immediately (indexing 50 s → 143 ms on `sdc-smoke`); the residual ~0.04 points is the gate's absolute-path checkout-name artifact (decision log D-0006), not a ranking change. |
| 2.5 | Done | [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) v0.2 R20–R24; `crates/seeky-core/src/storage.rs` (`LexicalIndex`, `FilenameIndex`, `VectorIndex` and writer traits, `UnitRef`/`Scored`/`UnitFilter`/`BackendDescriptor`/`VectorSpace`, queries/changes, `FileSet`/`ChunkContext`/`Hydration`); `crates/seeky-store/src/index.rs` (FTS5, SQL-filename, exact-f32 adapters, `IndexBackends` registry, generation snapshots) and `backend_conformance.rs`; `crates/seeky-search` retrieves only through the traits, keeps the filename→ordinal-0 mapping, reports push-down/post truthfully, has no `seeky-store`/`rusqlite`/SQL dependency, and the PoC `SearchStore` is removed (`tests/inspection.rs`); R24 dimension/space checks; goldens and `filename_channel_orders_by_whole_seconds_like_the_poc` unchanged; [PR #39](https://github.com/bgeneto/seeky/pull/39); commits: `git log --grep "WP-2.5"` | In-SQLite writer traits remain declared but are applied by the store writer actor inside its transaction; external writers are WP-2.7–WP-2.9. Push-down uses one `IN (?,…)` file list, so its bind-limit refinement belongs to the backend bake-offs. No requirement is Verified (no benchmark report). The core-resident `FileSet`/`ChunkContext`/`Hydration` seam and the filename positional-score convention are in decision log D-0007. |
| 2.6 | Done | Stage 0 paper screen (10 screened candidates, exclusions with recorded licences, `candidates.md` §1 refreshed) and Stage A quality screen on the full pinned `dev` splits (`mldr-pt` 200q × 6,569 docs; `beir-scifact` 809q × 5,183 docs) at 512 tokens, all cached and repeat-verified in [`benchmarks/results/2026-11-28-embedding-bakeoff/`](../benchmarks/results/2026-11-28-embedding-bakeoff/README.md); `tools/model-export` screen harness, `model-lock.json`, and a newline-only JSONL fix with a regression test; [PR #53](https://github.com/bgeneto/seeky/pull/53) | Stage A finalists: compact `bekko-a8m`, `bekko-a25m`, `granite-97m-r2`; mid `gte-multilingual-base`, `arctic-m-v2`, `granite-311m-r2`; macro nDCG@10 67.54 / 66.89 / 63.24 and 67.28 / 66.91 / 66.21. Top five span 1.3 points with no per-query vectors, so they were a tie until Stage C, which chose the default below. Stage B is done ([PR #82](https://github.com/bgeneto/seeky/pull/82)): `bekko-a8m`/`bekko-a25m` (published mixed) and `granite-97m-r2` (fp16) pass parity (cos 0.9999-1.0000, R@100 0.9885-0.9988); `gte-multilingual-base` fp16 fails parity-on-load (0.9215) and is not deployable; `arctic-m-v2`/`granite-311m-r2` are timeboxed out. Recommendation: **compact `bekko-a8m`** (best deployed nDCG, lowest RSS/size); mid tier is a tie. Stage B S2 failed on the pre-fix vector path, so re-measure after the WP-2.9 scan fix; Stage C ran on the `sdc-v2` dev split (ADR-0047, ADR-0048) and confirmed the default. Ceilings `bge-m3`/`qwen3-0.6b` are priced but not screened (D-0022); `embeddinggemma-2` needs a maintainer licence decision. ADR-0043 carried the compact finalist into a provisional default; the confirming Stage C run is on the full `sdc-v2` **dev** split under [ADR-0047](../adr/0047-release-1-0-decides-on-dev.md), and [ADR-0048](../adr/0048-1-0-default-stack-confirmed-on-dev.md) makes the stack final for 1.0 (45.66 weighted nDCG@10; the challengers have no `dev` evidence and Stage B favored `bekko-a8m`). |
| 2.7 | Done | [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) R20–R24 unaffected; Stage A report [`benchmarks/results/2026-11-29-lexical-bakeoff/report.md`](../benchmarks/results/2026-11-29-lexical-bakeoff/report.md) with raw TREC runs, per-slice screens, and the candidate manifests, under [ADR-0030](../adr/0030-lexical-engine-and-analyzer.md) (Accepted, delegated); `crates/seeky-store/src/analyzer.rs` (analyzer as component configuration: FTS5 `unicode61` folded/unfolded, `porter`, `trigram`, typed error on an unknown config), `crates/seeky-store/src/{schema,reader,index}.rs` (tokenizer rendered from the owning generation's recipe; trigram query translation), `crates/seeky-store/src/tantivy_index.rs` (Tantivy 0.27 challenger behind the off-by-default `lexical-challenger` feature, not registered in `IndexBackends`), `crates/seeky-store/tests/{lexical_variants,backend_conformance,tantivy_challenger}.rs`, `crates/seeky-store/examples/lexical-screen.rs` (Stage A driver), the `lexical` area in `tools/seeky-bench/src/bakeoff.rs` plus `configs/lexical-screen.json`, and the `candidates.md` §7 Stage 0 refresh; default textual behavior, goldens, and `filename_channel_orders_by_whole_seconds_like_the_poc` unchanged; [PR #41](https://github.com/bgeneto/seeky/pull/41); commits: `git log --grep "WP-2.7"` | Remaining: Stage B on T1/T1-emulated (S1/S5/R3, interference, RSS, repetitions) and a paired significance test; a document-level candidate-depth experiment in `seeky-search` before Tantivy can be fairly priced (it covers 3.08 vs 2.88 relevant documents per query at 400 passages but loses at the deployed 100); per-language analyzer routing for a mixed pt/en corpus; external-component wiring (generation marker, manifest, outbox replay, rebuild) if Tantivy is adopted; `sdc-v1`/`sdc-s` dev for a larger screen. No requirement is Verified. ADR-0030 is accepted and keeps the as-built FTS5 default; Stage B, the paired path, and document-level depth stay with WP-2.7, per-language routing with WP-3.9, and external wiring with the adopting WP. |
| 2.8 | Done | Stage A report [`benchmarks/results/2026-11-29-filename-bakeoff/report.md`](../benchmarks/results/2026-11-29-filename-bakeoff/report.md) and raw TREC runs for the as-built SQL matcher vs FTS5 field, `fst` term dictionary, and in-memory trigram, under [ADR-0031](../adr/0031-filename-index.md) (Accepted, delegated); `crates/seeky-store/src/filename_challenger.rs` behind the off-by-default filename challenger feature, `tests/filename_challenger.rs`, the `filename` bake-off area and `configs/filename-screen.json`, and the candidates §8 refresh; default SQL behavior, whole-second ordering, and goldens unchanged; [PR #47](https://github.com/bgeneto/seeky/pull/47) | The as-built SQL matcher loses 0.46–0.50 nDCG@10 on the fixed dev screen and ranks `filename_partial` at 17–29 where every challenger ranks it 1–2; the three challengers are a tie within noise at n=40, so the default stays `sql-filename`. Remaining: Stage B on T1/T1-emulated, a larger paired-significance screen, and the external-component wiring if a challenger is adopted. No requirement is Verified; ADR-0031 is accepted and keeps `sql-filename`. Stage B, `sdc-s`, and the paired test stay with WP-2.8; `modified` in `FileChange` is a SPEC-0006 amendment; the smoke-gate re-baseline is WP-1.8/maintainer; external wiring is the adopting WP. |
| 2.9 | In progress | Stage A vector/quantization screen on `mldr-pt` and `beir-scifact` dev: exact f32 (as built), flat f32 control, flat int8, int8+rescore, binary, binary+rescore, and USearch f32/i8 at ef 256, with the same six WP-2.6 finalists; challengers behind off-by-default features, the `vector` bake-off harness and `configs/vector-screen.json`, raw runs, `matrix.md` and the report in [`benchmarks/results/2026-11-29-vector-bakeoff/`](../benchmarks/results/2026-11-29-vector-bakeoff/report.md); [PR #62](https://github.com/bgeneto/seeky/pull/62) | [ADR-0034](../adr/0034-dense-vector-index-and-quantization.md) is Accepted; the default stays `exact-f32`. Measured: the as-built scan was 454-628 ms p95 at 5-6.6k passages (S2 is 120 ms) versus 0.79-3.82 ms over one buffer; the access-path defect is fixed (PR #66): 13.0-15.5x faster with bit-identical scores and a bounded mmap window, and the stale vector-screen example is ported. `int8-rescore` is the only compression exact on every space (Q5 1.0000) and clears R4 at 384 dims (2.00 GB/1M); nothing clears Q5 and R4 at 768 dims. ADR-0034 is accepted with `exact-f32` staying; remaining: Stage B (100k, T1-emulated), Stage C on `sdc` test, and a paired path before any default change. No requirement is Verified. |
| 2.10 | In progress | Stage A chunking bake-off on `mldr-pt` dev (200q) and `sdc-smoke` dev: the deployed 1,200/200 char window vs seven token plans, four structure-aware plans, and the heading header; `ChunkPlan`/`ChunkStrategy` in `seeky-extract`, the `SEEKY_CHUNK_PROFILE` wiring in `seeky-engine` (default path unchanged), the `chunk_sizes` measurement tool, raw runs and the report in [`benchmarks/results/2026-11-29-chunking-bakeoff/`](../benchmarks/results/2026-11-29-chunking-bakeoff/report.md); [PR #59](https://github.com/bgeneto/seeky/pull/59) | Quality is a tie (all paired 95 % CIs contain zero; default unchanged; [ADR-0033](../adr/0033-chunking-recipe-and-context-header.md) accepted; its 256/32 target is not adopted). Defect found: the structure chunker overshoots its budget (27.2 % of chunks over 512 real tokens at 384/48, 3.1 % at 256/32, 66.6 % at 512/64; window families at most 0.02 %), so the budget fix (oversized-sentence split, bounded anchor reach) is a prerequisite before any recipe is promoted. The budget fix is merged (PR #64): overshoot is 0.00 % at 256/32 and 0.01-0.05 % at 384/48 (was 3.12 % / 27.18 %). ADR-0033 is accepted with 256/32 as the target and 384/48 viable after the post-fix quality re-measure; remaining: that re-measure, dense-space evidence in WP-2.6 Stage B, and the config-snapshot key when the profile stops being a benchmark override. The driver's `-Stage chunking` pair (current 384/48 vs the 256/32 target) is committed ([PR #128](https://github.com/bgeneto/seeky/pull/128)). The Q1 re-run measured the pair plus the deployed window on the new `sdc-v2` dev index: 384/48 **52.62** (cross 24.63), 1,200/200 **52.68** (24.63), 256/32 **49.72** (16.36, 14,146 chunks vs 8,344). The target loses 2.90 overall and 8.27 cross-lingual, so the code default 384/48 stays; no default changed. The 1,200/200 control also shows the cross-lingual regression is the added document set, not the chunking plan (Q1 report). |
| 2.11 | Done | Stage 0 re-verified at source on 2026-11-29 (8 survivors with licence/revision/ONNX-or-runtime path); Stage A CER/WER, hallucination, and anchored-phrase retrieval-impact proxy over 20 dev pages in the reference runtimes; finalists: CPU PP-OCRv6 tiny (6.2 MB), PP-OCRv6 medium (138.6 MB), `Windows.Media.Ocr` (0 MB, Windows-only; committed adapter + `winsdk==1.0.0b10`), GPU PaddleOCR-VL 1.5 / DeepSeek-OCR / MiniCPM-OCR 1.0 (unmeasured); Florence-2 base/large screened out (truncation CER 44–47%, base emits text on all blank pages); `tools/model-export/ocr_screen.py` and its tests, `docs/benchmarks/results/2026-11-29-ocr-screening/`, candidates §5; 157 pytest tests; [PR #42](https://github.com/bgeneto/seeky/pull/42) | Done for the CPU tier, which is the 1.0 tier (ADR-0049). The GPU-tier Stage A, the PaddleOCR-VL page pipeline and a larger no-text slice for O4 moved to WP-5.2 to WP-5.6 (Deferred post-1.0); the `seeky-eval` retrieval recompute is WP-3.8’s. OCRia and OXR-1.0 are excluded on licence; Tesseract/`ocrs` are priced but not run (own engines). No default OCR model and no ADR; retrieval impact is a documented proxy because the judged scanned-document slice does not exist yet (D-0009). |
| 2.12 | Done | [ADR-0043](../adr/0043-default-text-embedding-model.md) names `bekko-embedding-v1-a8m@c721113d` (deployed `published_mixed` graph, SHA-256 `5f9c543…`) the provisional default text embedder; the pack recipe with the emitted `model.json` (`371cd292…`), the 16-record parity load check, and the MIT bundle is in [`tools/model-export/recipes/bekko-a8m/`](../../tools/model-export/recipes/bekko-a8m/README.md); the pack loads and serves through `SEEKY_MODEL_DIR` (3,255 hits / 40 `sdc-smoke` dev queries); B1-HEAD vs B0 is `+5.15` weighted nDCG@10 [CI +2.43, +8.04] on `sdc-v1` dev in [`benchmarks/results/2026-11-30-b1/`](../benchmarks/results/2026-11-30-b1/report.md); the catalog entry is the committed `crates/seeky-provision/manifests/stable.json` naming `embed/bekko-a8m/c721113d` at 164,668,758 B ([PR #116](https://github.com/bgeneto/seeky/pull/116)); publishing remains the maintainer's three actions. | Stage C is confirmed on `sdc-v2` dev (ADR-0047/ADR-0048): the default stack weighs **45.66** weighted nDCG@10 against BM25-only 28.98 and dense-only 33.34, with the identifier repair contributing +11.48 [+7.82, +15.26] on the same index and no category losing more than 2.0 points, in [`results/2026-11-30-stage-c-dev/report.md`](../benchmarks/results/2026-11-30-stage-c-dev/report.md). The two challengers' deployed packs were not retained, so no `dev` evidence exists for them; Stage B put `bekko-a8m` ahead, and the default stands. Their re-run needs a measured pack and a new ADR. No held-out confirmation (ADR-0047). The Stage C artifacts and driver are committed ([PR #128](https://github.com/bgeneto/seeky/pull/128)): the predeclared candidates, the frozen config, a dev-only driver that passes `--judgment-set sdc-v2`, and the screen/deploy commands; the WP-1.8 smoke gate stays green. The Q2 regressions were repaired by the Q1 identifier fix (+11.48 [7.82, 15.26] on `dev`; `exact_identifier` +17.72), and the non-Latin slice (n=11) stays a disclosed finding. The two findings this row carried are closed: `compare` refuses runs whose config hashes differ unless an ADR is named (`compare_refuses_runs_with_different_config_hashes`, WP-1.2) and the adapter preflights the selected variant (WP-2.1). A deployed-pack re-run of the two challengers is plan §16 (PERF QUEUE), not a deliverable here. |
| 2.13 | Done | [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) R20–R23 and [SPEC-0006](../specs/SPEC-0006-storage-index-backends-and-generations.md) R25–R30; `seeky-core` modality/locator/tagged-ranking types and `VisionEmbedder`/`ImageInput`; `seeky-infer/src/vision.rs` (manifest-driven preprocessing, lazy vision sessions, raw-byte parity, `unload`) plus the `image` crate (MIT/Apache-2.0, png/jpeg/webp) and text-only residency checks; `seeky-store` channels, `visual_units`, per-modality vector instances, lazy instance opening, and the positive text-generation invariant (`text_generation_requires_lexical_and_filename`, `non_text_generation_rejects_lexical_component`); `seeky-search` rank-only fusion over a variable list of tagged rankings; tests `crates/seeky-store/tests/modality.rs`, `crates/seeky-infer/tests/vision_onnx.rs`, engine inspection; text goldens and the WP-1.8 smoke gate unchanged; [PR #40](https://github.com/bgeneto/seeky/pull/40); commits: `git log --grep "WP-2.13"` | No visual model, weights, or visual indexing lane is added; image input is capped at 16 MP/64 MiB and `token_budget` is carried but not applied until a visual model exists. The text query path never opens/stats a vision component. SPEC-0005 is now Implemented (all 30 requirements); SPEC-0006 is Accepted with 30/40 (R31–R40 are WP-3.7). No requirement is Verified (no benchmark report). Modality/preprocessing choices are in decision log D-0008. |
| 3.1 | In progress | SPEC-0007 R1, R2, R4, R5, R7-R9, R11-R14, R31, R32, R35, R36, R39-R42: the job/governor/status types in `seeky-core::indexing`; durable job rows, migration v3, and the two atomic data commits in `seeky-store`; the scheduler, governor, instance lock, ingress gate, live removal, and the v1 façade in `seeky-engine`; `seeky-engine/tests/indexing_pipeline.rs` (17 tests) and the migration/coverage/crash suites; [PR #56](https://github.com/bgeneto/seeky/pull/56) | Remaining: R6/S5 indexing-throughput evidence and R13's kill half (needs an engine child-process harness). `hw-tests` was not run locally; CI covers it. No default change; the smoke gate and goldens are green. |
| 3.2 | In progress | SPEC-0007 R6, R15-R21, R37: one fast `CommitFile` per file (row, signature, hashes, language, token estimates, passages, lexical/filename entries) with no inference on the path; a semantic lane that batches a file's cache-missing passages by token length and bounded windows, commits each through the single writer, re-materializes cached vectors for new passage ids, and completes only when every passage has a vector; per-lane status, query-yield at window boundaries, crash boundaries on both sides, and the fast/semantic tests in `two_speed.rs`; I1 14 ms / I2 15 ms / S5 0.89-1.08 on the fixture model in [`benchmarks/results/2026-11-29-two-speed/`](../benchmarks/results/2026-11-29-two-speed/report.md); [PR #68](https://github.com/bgeneto/seeky/pull/68) | Remaining: `sdc-s`/declared-T1 reruns with the deployed embedder (WP-2.12), full-speed S5, and the WP-3.3 cache/rename checks. The 1.0038 smoke drop was a checkout-mtime artifact, fixed by pinning both checkouts' corpus mtimes (D-0068); no ranking change. |
| 3.3 | Done | SPEC-0007 R22-R26: the content-addressed embedding cache is verified on the two-speed lanes; rename/move/copy reuse vectors with no inference, text/generation/recipe changes miss, the cache survives reopen, crash boundaries reuse committed vectors, and a corrupt cache row is now a counted Miss (it used to be served as an empty vector); counting-fake harness and the I5 report in [`benchmarks/results/2026-11-29-embedding-cache/`](../benchmarks/results/2026-11-29-embedding-cache/report.md) (1,829 passages reused, 0 inference on rename/move, I5 = 0); [PR #87](https://github.com/bgeneto/seeky/pull/87) | I5 is a count gate with a fake embedder; the deployed-model repetition waits for WP-2.12. R25 space-change is proven hardware-free by `generation_change_misses`. No default change. |
| 3.4 | In progress | SPEC-0008 R1-R5, R7, R9, R13-R15, R17-R24: structured blocks/locators for every Appendix A format, the offset-mapped normalizer (NFC from generated UCD 17 data, no new crate), de-hyphenation, document and per-block language, OCR candidate metadata, and model-independent chunking in `crates/seeky-core/src/extraction.rs` and `crates/seeky-extract/` (formats, registry, detect, xml, zip, language, chunking); `tests/format_goldens.rs`, `tests/malformed_inputs.rs`, and the PDF golden under `hw-tests`; [PR #55](https://github.com/bgeneto/seeky/pull/55) | Engine wiring landed ([PR #111](https://github.com/bgeneto/seeky/pull/111)): `Engine::open` always uses `InProcessExtraction` (PDFium when configured), `SEEKY_CHUNK_PROFILE` selects only the benchmark chunking plan, `AsBuiltExtraction` is removed, the scan and ingress classify from `seeky_core::SUPPORTED_EXTENSIONS`, empty/image-only files keep a file row and a typed job reason, and `tests/extraction_wiring.rs` covers every Appendix A document format and tests the R6 classification gate, the R8 Engine behavior and the SPEC-0008-R21 token estimate; R6 and R8 are Implemented: `code_files_are_not_indexed_when_the_setting_is_off` and `empty_and_image_only_documents_keep_a_filename_entry` pass (the R6 desktop toggle is WP-7.6/SPEC-0014-R63) and R16 stays wholly Open. SPEC-0002 `lexical.json` is baseline 2 (D-0015) and the progressive fixture is re-captured. Post-#112 proof indexes 8,110/9,000 documents (5,589 as built; every non-PDF document), passages 5,829 → 8,344, weighted nDCG@10 0.2504 → 0.3222 (+7.17 points [4.56, 9.90]), non-Latin 0.2519 → 0.2943, in [`results/2026-11-30-extraction-wiring/`](../benchmarks/results/2026-11-30-extraction-wiring/report.md) (dev machine); [ADR-0044](../adr/0044-structured-extraction-default.md) is accepted. Remaining: the T1 fidelity/truncation report, PDFium in the measured path, the `hybrid-cpu` re-capture, the `sdc-smoke` re-baseline under [ADR-0044](../adr/0044-structured-extraction-default.md), and R16's analyzer-change half. R10-R12 (deadlines/limits/fuzz) are WP-3.5; R11's worker transport is WP-3.5; the per-chunk token estimate (SPEC-0008-R21) is tested with the engine, and R16 stays wholly Open pending a store/engine analyzer API. No new dependency; Unicode data attributed in `NOTICE.md` (D-0043). **New finding (Q1 report):** the 8,110-document index regresses the `sdc-v2` dev cross-lingual slice from 45.07 to 24.63 (−20.44 [−31.37, −11.09]) against the old 5,589-document index on the same v1 path; the 1,200/200 character window is identical (24.63), so the added document set, not the chunking plan, is the cause. Q2 is not met on this index until a cross-lingual retrieval route or language prior is measured (`docs/benchmarks/results/2026-11-30-q1-candidates/report.md`). |
| 3.5 | In progress | SPEC-0008 R10/R11 Implemented and R12's targets/corpus/budget in place: `GuardedExtraction` (deadline, memory gauge, `catch_unwind`), the in-process/fake-worker conformance suite, nine cargo-fuzz targets with a 36-seed corpus and the RTF char-boundary fix (`fdef3a3`), the 12 CPU-hour-per-family-per-month budget, and bounded post-fix fuzz windows (nine families, zero panics) in [`benchmarks/results/2026-11-29-extraction-hardening/`](../benchmarks/results/2026-11-29-extraction-hardening/report.md); the `fuzz-smoke` CI job and `fuzz-soak.yml` are added; [PR #58](https://github.com/bgeneto/seeky/pull/58) | R12 stays Open: the first scheduled soak (run `46430144448`) is 0.100278 CPU-hours per family ([report](../benchmarks/results/2026-11-30-fuzz-budget/report.md)). F2 is resolved by [ADR-0032](../adr/0032-release-builds-unwind-for-extraction-isolation.md) (accepted): release builds use `panic = "unwind"`, SPEC-0001-R8 is v0.3, and the non-test release gate `cargo run --release -p seeky-engine --example extraction_panic_gate` runs in CI; the size/latency report is a WP-9.4 follow-up, with the worker transport as the fallback. F1 (RTF slice panic) is fixed and covered by `non_ascii_control_symbol_does_not_panic`. |
| 3.6 | Done | SPEC-0007 R27-R30: startup reconcile with a parallel, cancellable stat walk, whole-second size/mtime skip, identity renames (`file_key` on Unix; cache-backed delete+create on Windows), crash resume, and status/events; the I4 report in [`benchmarks/results/2026-11-29-reconcile/`](../benchmarks/results/2026-11-29-reconcile/report.md) (clean `sdc-s` walk 31 ms, 205,774 files/s, ≈161× inside the 5,000 ms budget; full tree 59 ms, 108,966 files/s; search p95 112.9 ms while walking with no lock held) and the USN/FSEvents screen (USN needs admin, FSEvents absent: stat walk kept, no accelerator, no ADR); [PR #57](https://github.com/bgeneto/seeky/pull/57) | R37 is Open and belongs to WP-3.2 (its two lane crash tests); nothing else in this row is open. The walk keeps the whole-second skip (D-0047) while the watcher uses exact nanoseconds; `FileKey` is `None` on Windows, so identity renames are Unix-tested and Windows uses the cache-backed delete+create path (D-0050); the store surface gains `file_key`/`RenameFile` without a migration (D-0050). |
| 3.7 | In progress | SPEC-0006 R31-R40: generations build in the background while the active one serves; promotion is atomic and only after completeness/verification, readers never see a half-built generation, GC removes only unreferenced/crash-leftover generations with disk accounting, cache keys are generation-scoped, and a failed build leaves the active generation intact; 19 store + 3 engine tests and the rebuild/disk report in [`benchmarks/results/2026-11-29-generations/`](../benchmarks/results/2026-11-29-generations/report.md); [PR #91](https://github.com/bgeneto/seeky/pull/91) | The deployed-model S5/R3/R4 run on `sdc-s`/`sdc-m` is outstanding (needs installed ONNX assets); the ignored S5 harness and local estimate are in the report. No default/golden change; smoke gate is green. |
| 3.8 | In progress | [ADR-0049](../adr/0049-cpu-ocr-default-ppocrv6-tiny.md) (2026-11-30): PP-OCRv6 tiny det+rec is the provisional CPU default, OCR on by default, no GPU pack for 1.0. Slice 1 merged ([PR #133](https://github.com/bgeneto/seeky/pull/133), `b6a507b`): SPEC-0009 R2, R8, R9, and R29 Implemented. The engine recognizes lines one at a time from the manifest (D-0149) and is not wired into indexing. | Slice 2 is in [PR #143](https://github.com/bgeneto/seeky/pull/143): SPEC-0009 R16, R17, and R18 Implemented (`only_candidate_pages_are_rendered`, `image_file_is_page_one`, `ocr_image_decode_never_panics`, `ocr_deadline_is_permanent_and_keeps_the_previous_version`). Remaining: (3) engine scheduling, typed outcomes, provenance and `source = 'ocr'` passages (R11-R15, R19-R22, R25-R28); (4) the `OcrPack` provisioning entry and the Settings switch (R6 stays Open there; R7's OS adapter is unused under ADR-0049); (5) the `dev` Stage B/C report against O1-O4 and S2/S5 (R23, R24) that confirms or supersedes ADR-0049. Scanned pages stay `ImageOnly` until slice 3. |
| 3.9 | Done | SPEC-0008 R16; merged ([PR #120](https://github.com/bgeneto/seeky/pull/120)): `seeky-store::AnalyzerPolicy`/`AnalyzerRouting` put the analyzer in the lexical build key and the generation recipe while vectors are reused (`analyzer_change_rebuilds_lexical_only`, counting embedder embeds zero), and `ReadSnapshot::document_languages` feeds the router; the default stays `Uniform` (byte-identical config). The English-stemming screen on `sdc-smoke` loses 3.06 nDCG@10 points (pt −4.02), so no routed policy is adopted yet. | Engine selection is merged ([PR #127](https://github.com/bgeneto/seeky/pull/127)): `SEEKY_ANALYZER_POLICY` (`uniform` default, `by-document-language`) is read at open, routes from the indexed document languages, rewrites only the lexical recipe, and keeps a mixed pt/en corpus `Uniform` (SPEC-0008 Q15, D-0131); `ensure_text_analyzer_rewrites_only_the_lexical_member` and `routed_analyzer_is_selected_from_the_corpus_tags` pass. The `sdc-v2`/`mldr-pt` dev rerun that remains is a measurement, not code, and sits in plan §16 (PERF QUEUE). |
| 4.1 | Done | SPEC-0010 R1-R10 and R12: `RankingConfig` and the diagnostics/event types in `seeky-core::ranking` (canonical JSON + in-crate SHA-256, validated ranges); `seeky-search` refactored into `query/`, `retrieve/`, `fuse/`, `document/`, `rerank`, `diversity`, `pipeline`, `outcome`, preserving the v1 hits/scores/order and goldens; 14 property tests for stage order, determinism, dedupe, bounds, cancellation, and config threading; [PR #65](https://github.com/bgeneto/seeky/pull/65) | The two leftovers belong elsewhere and are recorded there: rerank-pair cancellation in WP-4.8, duplicate clustering in WP-4.5. SPEC-0010-R58 is Implemented (WP-4.1): `Engine::search_ranked` returns the frozen `SearchOutcome` plus `RankingDiagnostics`, is not a shell command, and the v1 snapshot fixture is byte-identical; the post-R58 B1 run on `sdc-v1` dev (structured extractor now default, so cross-commit drift) scores weighted nDCG@10 34.51 (+5.04 [2.32, 7.87]) with a `cross_language` Q2 miss (−2.46). `search_with_ranking` is not yet used by the shell; the smoke gate and goldens are unchanged. The run record now carries `ranking_config_version`/`ranking_config_hash` as separate fields (`run_record_carries_ranking_config_hash`). |
| 4.2 | In progress | SPEC-0010 R13-R22: the query analyzer (bounded Latin folding, identifier/filename-like rule tables, `ext:`/`in:`/ISO + pt/en relative dates with a supplied `now`), the four query classes with per-class budgets/emphasis, phrase-survival ordering, inline filters merged into the existing report, and `search_with_ranking_in`; `RankingConfig` shape and hash unchanged, goldens byte-identical; 12 integration + 37 unit tests and the `sdc-smoke` class report in [`benchmarks/results/2026-11-29-query-router/`](../benchmarks/results/2026-11-29-query-router/report.md); [PR #73](https://github.com/bgeneto/seeky/pull/73) | Engine wiring is the remainder, and it is why this row is back to In progress: the engine passes `QueryEnvironment::default()`, so `now`, the extension registry and the `in:` roots stay inert in the app (audit B2, `crates/seeky-engine/src/engine.rs`). Inline filters are post-filters (R17 permits); identifier queries skip Refined by class. The class is now honored by the lexical retriever ([PR #130](https://github.com/bgeneto/seeky/pull/130)): identifier tokens are required exact terms while the context stays optional, and a non-identifier query keeps the as-built form byte for byte. On `sdc-v2` dev, same index and config, weighted nDCG@10 rises **+11.48 points** [+7.82, +15.26] (`exact_identifier` +17.72, `known_item` and the Japanese cases follow) with Recall@100 a tie, in [`results/2026-11-30-q1-identifier-fix/report.md`](../benchmarks/results/2026-11-30-q1-identifier-fix/report.md); no config value moved and no category lost more than 2.0 points. |
| 4.3 | In progress | SPEC-0002 v2 §10 (R26-R49): `seeky-core` session/emission types and telemetry schema 2; the `seeky-search::progressive` seam emitting Instant -> Hybrid -> Refined -> Reranked through the one pipeline body; `seeky-engine` `start_search` (validation before supersession, bounded update hand-off, typed/idempotent cancel, exactly-once terminal outcome, 4-visible/8-live admission, `SearchBusy`, shutdown cancel/`ShutdownTimeout`, query-embedding LRU, capabilities/index-control publication, schema-2 snapshot with the authoritative ranking object); 89 engine session tests + 4 unit tests and `progressive_emissions.json`; [PR #95](https://github.com/bgeneto/seeky/pull/95) | R46 is implemented ([PR #100](https://github.com/bgeneto/seeky/pull/100)): `start_search` with the declared forwarding loop, the `cancel_search` registry, `get_capabilities`, 16 shell tests; the UI migration is WP-7.3. Remaining: the S1-S6 report on `sdc-m` and randomized property tests (proptest, fixed seeds). The store-side pin is a lease ([PR #126](https://github.com/bgeneto/seeky/pull/126)): `Store::lease()` pins the published set under the promotion lock, `read_leased` opens each snapshot against the leased generation, and `Drop` releases it deterministically; `pinned_lease_survives_a_concurrent_generation_switch` and `dropped_lease_allows_reclamation` pass. R31 stays Open because the `seeky-search` pipeline still takes one hydration handle for a pass, so the session keeps one WAL snapshot across inference. A session that fails **after** admission now transports one typed terminal failure on the channel (SPEC-0002 v2.1, D-0132); the R27 UI half merged ([PR #125](https://github.com/bgeneto/seeky/pull/125)). The WP-1.8 re-baseline for the schema-2 config hash is authorized by [ADR-0039](../adr/0039-config-snapshot-v2-rebaseline.md) (only config-hash equality is waived; every other gate rule stays); after merge `main` is the schema-2 baseline. |
| 4.4 | Done | SPEC-0010 R23-R27: document grouping with passage cap/counters, the weighted p_max/p_topk/coverage/title/consensus/length-prior aggregation with exact §5.4 normalization, independently disableable signals, deterministic order, cap reporting through `DepthReport`, and the leave-one-out ablation report in [`benchmarks/results/2026-11-29-document-layer/`](../benchmarks/results/2026-11-29-document-layer/report.md); 14 spec-named tests; [PR #74](https://github.com/bgeneto/seeky/pull/74) | The real-corpus check landed with the Q1 re-run on the new `sdc-v2` dev index: document+dedupe off scored 53.84 vs 53.43 for the all-1 layer (+0.41, category losses under 0.8), and the `pmax` weight table was byte-identical to all-1. The layer stays enabled with the SPEC-0010 §4.2 weights; the loss is a small band, not a default change. The fixture ablation reports only `p_topk` as independently significant, honestly. No default/hash change from this row; the MMR default is ADR-0051, while the fusion candidate is measured but not adopted. |
| 4.5 | Done | SPEC-0010 R28-R33: exact-hash and 64-bit SimHash collapse guarded by extension/size/version group, canonical choice (score, mtime, path quality, id) that never removes the top result, idempotent passage dedupe, boilerplate down-weighting that never deletes, counted missing digests/hydration, and `RankingOutcome::duplicates`; Q4 evidence in [`benchmarks/results/2026-11-29-near-duplicates/`](../benchmarks/results/2026-11-29-near-duplicates/report.md); default keeps dedupe off and the config hash unchanged; [PR #81](https://github.com/bgeneto/seeky/pull/81) | Q4 passes under [ADR-0036](../adr/0036-q4-gate-counts-collapsible-duplicates.md) (D-0077) with the SPEC-0003-R33 metric ([PR #85](https://github.com/bgeneto/seeky/pull/85)): collapsible duplicate rate 14.17% -> 0.00% (target <= 5%), family Recall 0.4774 -> 0.5216 (not lower); the all-kinds rate is 15.42% and is exactly the extension/version/scan cases R29 protects. Threshold 12 is measured but not adopted. Passage-vector hydration is a SPEC-0006/WP-4.3 follow-up. |
| 4.6 | In progress | SPEC-0010 R35-R39: dense calibration applied before ranking and truncated per length bucket, rerank bucket calibration before re-aggregation (raw model score kept in the cache), the shared document length prior, a `Length` stage event and per-bucket report, off-by-default defaults with the v1 hash/goldens unchanged, and typed non-finite errors; length-stratified ablation in [`benchmarks/results/2026-11-29-length-bias/`](../benchmarks/results/2026-11-29-length-bias/report.md) (+0.19 dense, +0.37 prior, +0.24 rerank, +0.49 all on a 4-query fixture); [PR #83](https://github.com/bgeneto/seeky/pull/83) | R34 (BM25 k1/b) is implemented as a query-time carrier ([PR #127](https://github.com/bgeneto/seeky/pull/127), [ADR-0046](../adr/0046-bm25-parameters-with-the-query.md)): `Bm25Parameters` travels on `LexicalIndex::search_with_bm25`, `seeky-search` reads `length.bm25_k1/b` and keeps the stock path for the as-built pair (`as_built_default_is_byte_identical`, `bm25_parameters_reach_the_lexical_query`), and no rebuild or migration is needed to tune a value. The values stay 1.2/0.75; a measured tuning decision is a separate report. |
| 4.7 | Done | SPEC-0010 R40-R43: the fusion challenger set (RRF k 10/30/100, weighted RRF by retriever and query class, normalized convex combination) behind config, with rank-not-score invariants and determinism tests; the `sdc-smoke` dev bake-off in [`benchmarks/results/2026-11-29-fusion-bakeoff/`](../benchmarks/results/2026-11-29-fusion-bakeoff/report.md) and accepted [ADR-0035](../adr/0035-fusion-default.md); [PR #78](https://github.com/bgeneto/seeky/pull/78) | Explicit tie in the original `sdc-smoke` screen, no adoption then: `convex-fname-low` and `wr-fname-010` beat the baseline in nDCG but lose Q2 on cross-lingual and filename categories, and no fusion row beats the best single retriever; `rrf` k=60 equal weights stayed. The Q1 re-run on the new `sdc-v2` dev index (same corpus/judgments/model) measured the identifier-emphasis table (`query_class_weighted`, identifier `filename` 0.1) at **56.56** vs 51.69 for `rrf` + MMR 0.25 (+4.87; `exact_identifier` +21.17, `known_item` +6.28, no category loss), and **58.30** with MMR off. ADR-0051 does **not** adopt it: ADR-0035 decision 3's single-retriever, second-`dev`-set, and S2 conditions are not demonstrated on the new index, and the new-index cross-lingual blocker is open. `rrf` stays the default; the candidate is the next fusion experiment after that route. |
| 4.8 | In progress | SPEC-0010 R44-R49: deterministic pair selection from the top documents with the 10-pair floor/S6 headroom skip, micro-batched `score_pairs` with configured options, navigational/identifier skip, a bounded SHA-256 keyed rerank cache, fail-open on absent/error/non-finite/overrun/cancel, and Rerank -> Reaggregate -> Diversify; the `sdc-smoke` report in [`benchmarks/results/2026-11-29-reranker/`](../benchmarks/results/2026-11-29-reranker/report.md); [PR #80](https://github.com/bgeneto/seeky/pull/80) | Q6 and S6 are not evaluable: no ONNX cross-encoder exists (WP-2.3 not triggered), so the matrix is pending; the fail-open identity is measured (all metrics +0.000000) and the seam costs 244/277 us p50/p95. Construction and the engine-owned cache are merged ([PR #129](https://github.com/bgeneto/seeky/pull/129)): `ModelRegistry::load_rerank_pack` is the one entry point with typed `NoManifest`/`NotAReranker` no-ops, `RerankerCache` reuses the instance and invalidates on change, and a pack failure falls back to the fusion order (`Degraded{RerankerError}`); the hs-rerank-1 recipe (MIT, pinned, ≈195.1 MB optional pack outside D2) is committed. `rerank.enabled` stays default-off while no pack is named. Remaining: the Q6 and S6/K1 runs in the PERF QUEUE, the adoption ADR, and WP-2.3 only if the measured 10-pair p95 exceeds 1.5 s. |
| 4.9 | Done | SPEC-0010 R51-R54: real MMR over hydrated passage vectors (mean per document, cosine clamped), `jaccard_shingles`/`none` fallback when vectors are missing, λ/floor config, deterministic tie-break, ≤3 passages per document with new-aspect exceptions, quoted phrases never removed, and disabled = identity; Q7 report in [`benchmarks/results/2026-11-29-mmr/`](../benchmarks/results/2026-11-29-mmr/report.md); default stays off; [PR #89](https://github.com/bgeneto/seeky/pull/89) | Q7 is **not confirmed** with the initial `min_rel_ratio = 0.25` (-1.56 points on the exploratory slice, limit 1.0); floor 0 is -0.87 and improves distinct relevant directionally, so it is the WP-4.12 candidate. Full-dev λ0.8 raises nDCG +0.0142 and drops duplicate rate 0.2825 -> 0.1956 (Holm p 0.001). The `sdc-v2` dev candidate arms are committed (`q1-mmr-floor0`, `q1-fusion-ident-emphasis`), and the short-list guard fix (`e804690`) let the re-run complete. On the same new index, MMR 0.25 scored 51.69 vs 53.43 with MMR off (mixed 61.21 vs 73.84; duplicate rate 0.01904 vs 0.01834) and floor 0 was byte-identical to off. [ADR-0051](../adr/0051-progressive-ranking-default.md) sets `diversity.enabled = false`; the Q7 candidate is a tie with off, not adopted. The new-index cross-lingual finding is in [`2026-11-30-q1-candidates/report.md`](../benchmarks/results/2026-11-30-q1-candidates/report.md). |
| 4.10 | Done | SPEC-0011 R1-R24, R26, R30-R33: exact-slice snippets with one char conversion, grapheme-safe windows, pt/en/CJK segmentation, folding highlights, structured truncation flags, a model-free heuristic scorer with fail-open (`Degraded` at the Snippets stage), pipeline integration over the shown results, and the `sdc-smoke` report in [`benchmarks/results/2026-11-29-snippets/`](../benchmarks/results/2026-11-29-snippets/report.md); 44 requirement-named tests; ranking config shape v2; [PR #84](https://github.com/bgeneto/seeky/pull/84) | Not Verified: the judged `sdc-smoke` passages are shorter than one window, so scorer quality is only discriminated by the committed long-passage fixture; S3/S4 end-to-end and the model challengers await provisioning. R25/R27/R28/R29 stay Open (trait-backed/not benchmarked/cache). No default change; the smoke gate passes unchanged. |
| 4.11 | Not started | — | Gated |
| 4.12 | Not started | — | — |
| 5.1 | Done | SPEC-0012 R1-R14: core provider types (`HardwareProfile`, `ProviderState`/`ProviderAvailability`/`ProviderRefusal`, `EnergySample`, `WorkloadMeasurement` with `schema_version`/`peak_rss_bytes`, the pure total `select_provider`, diagnostics/events), asset-cache-only ORT/EP resolution that never touches `PATH`, bounded 250 ms-per-field detection, tuple-keyed measurement records, parity reuse and scoped refusal, all-or-nothing CPU fallback, once-per-tuple fallback events, the ADR-0022 EP gate, and CUDA refused before a session exists; `Auto` stays CPU-only because no provider is measured or registered; hardware-free selection/parity tests and the CUDA-freeze behavior; [PR #72](https://github.com/bgeneto/seeky/pull/72) | The engine surface is wired ([PR #94](https://github.com/bgeneto/seeky/pull/94)): `providers.*` settings, diagnostics/event forwarding, hardware/availability/measurements, policy persistence, and per-workload selection with `Auto` CPU-only and `Backend::Cpu` explicit; 19 unit + 6 integration tests and the smoke gate pass. WP-5.2-5.6 hardware evidence is deferred post-1.0 (ADR-0038); numeric settings are exposed but not yet applied to inference, and divergent per-workload policies conservatively stay CPU until an infer API change (D-0090). |
| 5.2 | Deferred (post-1.0) | — | [ADR-0038](../adr/0038-release-1-0-cpu-only-npu-deferred.md): 1.0 ships CPU-only |
| 5.3 | Deferred (post-1.0) | — | ADR-0038 |
| 5.4 | Deferred (post-1.0) | — | ADR-0038 |
| 5.5 | Deferred (post-1.0) | — | ADR-0038 |
| 5.6 | Deferred (post-1.0) | — | ADR-0038 |
| 5.7 | Done | SPEC-0012 R23/R24, ADR-0038: `ProviderKind::frozen_refusal` marks CUDA only; CUDA is never selected or registered in any policy/workload/power/governor combination, a stale library or dev override is refused before a session, an NVIDIA discrete GPU is no longer offered a CUDA tier, and the PoC code sits behind the non-default `cuda-poc` feature with a release guard; tests plus the `cuda_freeze` inspection; [PR #86](https://github.com/bgeneto/seeky/pull/86) | The engine `Backend::Cuda` selector and snapshot label still exist and resolve to a refused explicit CUDA; deprecating them is a WP-6.3/engine follow-up (D-0084). WP-5.2-5.6 are deferred post-1.0. Superseded by ADR-0053: WP-5.10 removes the freeze, `cuda-poc`, `ProviderKind::Cuda`, and `Backend::Cuda`; the freeze tests are retired. |
| 5.8 | Cancelled | ADR-0053 supersedes ADR-0050: the CUDA provider was never implemented and is removed. | — |
| 5.9 | Cancelled | ADR-0053 supersedes ADR-0050: the CUDA gate is replaced by WP-5.11. | — |
| 5.10 | In progress | SPEC-0012 v0.6 R39–R45: `ProviderKind::WebGpu`/`Backend::WebGpu`, native plugin registration through `ort` 2.0.0-rc.15 + ORT 1.32.x, parity-on-load, measured `Auto`, typed refusals, `WebGpuLoader`, the background-indexing rule in `SelectionInputs`, and removal of `cuda-poc`, `ProviderKind::Cuda`, `Backend::Cuda`, and `ProviderRefusal::CudaFrozen`; `hw-tests` `webgpu_default_embedder_matches_cpu_reference` selected WebGPU and passed parity on the deployed Bekko graph; workspace tests, fmt, clippy, and UI checks green; [report](../benchmarks/results/2026-11-30-webgpu-bekko/summary.md). | Back to In progress: SPEC-0012 R39 to R45 are Open in its §3 and the eight named tests do not exist yet (audit B5), so the requirement set claimed here is not proven. WP-5.11 still needs WP-6.8 and the `sdc-s` gate; Linux/macOS rows need their hardware lanes. |
| 5.11 | Not started | — | Needs WP-5.10, WP-6.8, and the workstation GPU; Linux/macOS rows need their hardware lanes |
| 6.1 | In progress | SPEC-0013 R1-R3, R5-R7: namespace-safe manifest v2 parsing (`deny_unknown_fields`, POSIX paths, duplicate checks, hash-pinned `model_json`, RFC 3339), Ed25519 `verify_strict` over exact bytes with compile-time keys and a private `VerifiedManifest` constructor, deterministic per-role/per-class selection with D1/D2/O3 verdicts, and `tools/seeky-publish` (hash, immutable upload, re-download/re-hash, sig then manifest, fake-store tests, no keygen); `ed25519-dalek` 3.0 (BSD-3) is the only new shipped dependency; [PR #63](https://github.com/bgeneto/seeky/pull/63) | R4 stays Open because its CI-scan inspections are orchestrator-owned. Remaining: the [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md) rework under SPEC-0013 v0.5 (embedded manifest replaces the signature path, R1-R5 back to Open; the publisher targets a draft GitHub release `assets-<manifest_id>` with the job token), then the maintainer's first publish (R32: trigger the workflow, publish the draft, merge the manifest). No key ceremony or bucket is needed any more. The rework is merged ([PR #115](https://github.com/bgeneto/seeky/pull/115)): the committed `manifests/stable.json` is compiled in, requests are `<source>/<sha256>` with HTTPS-only redirects, bundles are hash-named, `ManifestRejected` is the release refusal, and `.github/workflows/publish-assets.yml` uploads to a draft `assets-<manifest_id>` release with the job token. Remaining: the D2 report and the first publish (R32). |
| 6.2 | In progress | SPEC-0013 R8-R16, R29, R30: resumable download with `Range`/`Content-Range` and bounded retries, SHA-256 before use, atomic versioned install/cache, repair, signed offline bundles (containment before extraction), free-space precheck, path-free requests and typed errors, OS-trust HTTP transport behind the `http` feature, plus capability/coverage and the provisioning record; `ed25519-dalek` + `fs4` only, `cargo deny` clean; [PR #67](https://github.com/bgeneto/seeky/pull/67) | R17-R19/R21 are implemented on the provisioner side and stay Open until WP-6.3 wires the engine/store halves. The engine half is merged ([PR #126](https://github.com/bgeneto/seeky/pull/126)): `ProvisionSnapshot { capabilities, coverage }` is path-free per class, `Provisioner::snapshot()`, `ProvisionStatusSource::snapshot()` and `Engine::provision_snapshot()` are wired, with `snapshot_reports_capabilities_and_path_free_coverage` and `provision_snapshot_reports_capabilities_and_coverage`; the CI job building `seeky-provision --features http` is on `main` (`0bc8526`, job `provision-http`). Remaining: the concurrency measurement. SPEC-0013 v0.5 (ADR-0042) reopens R13, R15, R16 for content-addressed URLs, hash-named bundles, and `ManifestRejected`; the rework is merged ([PR #115](https://github.com/bgeneto/seeky/pull/115)). |
| 6.3 | Done | SPEC-0013 R17-R21: the engine reports provisioner-derived capabilities (lexical/filename ready before assets, semantic/rerank after verified assets + parity), survives restart from the installed set, forwards every `ProvisionEvent` once through the provisioner sink, reports exact per-root coverage (empty root 1.0, no generation 0.0) and blocks dense when the model space differs from the recipe; event payloads are path-free and v1 shapes unchanged; 12 engine/store tests; [PR #88](https://github.com/bgeneto/seeky/pull/88) | R19 is Verified only after the coverage-poll gate runs on T1/`sdc-m` (the dev-machine 2.1 ms p95 is not a budget claim); the maintainer queue carries that run. Shell channels stay SPEC-0014/WP-7.x. |
| 6.4 | Done | SPEC-0013 R23/R24: the Gety install discovery is gone, PDFium resolves from the application resources (typed `Unsupported` when absent), all path overrides are debug-only, the bundled OpenVINO IR (119.3 MB) and the model LFS rule are removed, the fuzz-corpus blobs stay LFS-tracked, and a repository-hygiene test rejects Gety paths and committed weights; real Windows bundles measure MSI 7.25 MB / NSIS 5.07 MB without PDFium in [`benchmarks/results/2026-11-29-distribution/`](../benchmarks/results/2026-11-29-distribution/summary.md); [PR #69](https://github.com/bgeneto/seeky/pull/69) | R22 stays Open and belongs to WP-6.8: the engine must resolve the runtime, the model, and PDFium from the installed asset set by asset ID (audit B1). PDFium now ships through `tools/seeky-pdfium` ([PR #92](https://github.com/bgeneto/seeky/pull/92)): the pinned `chromium/8179` archive and extracted library are SHA-256-verified per platform, staged atomically into the existing bundle resources, and cached safely; Windows x64 adds 3.93 MB MSI / 3.05 MB NSIS (D1 headroom retained), other platforms are estimated 3-4 MB and verified in WP-9.4. R22 closes with WP-6.8’s first-run asset resolution. ADR-0007 is Deprecated; `CONTRIBUTING.md` no longer needs a Gety install. |
| 6.5 | Done | SPEC-0013 R25-R27: the ADR-0022 licence gate refuses missing/forbidden/`review_required` assets unless the explicit flag is set (checked before the lock and any request), a deterministic notices document covers every installed asset and crate dependency with stable ordering and no paths/timestamps, `Provisioner::notices` serves the installed set, a `seeky-notices` generator produces the same bytes twice, and the flow makes no authentication call; 654 dependencies covered in the real-graph smoke; [PR #70](https://github.com/bgeneto/seeky/pull/70) | The notices *view* remains SPEC-0014/WP-7.6 (data only here). The engine should re-export/forward `Provisioner::notices` when the shell wires it; no ADR/default change. |
| 6.6 | Not started | — | — |
| 6.7 | Cancelled | ADR-0053 supersedes ADR-0050: no CUDA/vendor pack is implemented. | — |
| 6.8 | In progress | SPEC-0013 v0.8 R39–R42, R44: three platform `execution-provider` assets generated from the pinned PyPI wheels, pack recipes for byte-identical CI staging, manifest entries with MIT licence, upstream notices, and a Seeky component notice, local and draft-release publish (17 files), `Provisioner::plan_pack`/`remove_pack`, engine pack control, shell install/remove commands, and Settings buttons; provisioner/engine/UI tests green including the per-platform selection and pack install/removal tests. | Remaining: R43 the ONNX Runtime 1.32 runtime asset and first-run default-set wiring, R45 per-platform installed sizes in the WP-5.11 report. R39 to R45 are Open in SPEC-0013 §3 and their named tests are missing (audit B5); this row closes when both land. |
| 7.1 | Done | SPEC-0014 v0.2 R1–R9, R16, R17: `apps/desktop/src/i18n/`, `src/layout/previewWidth.ts`, `scripts/check-i18n.mjs`, `tests/unit/` (`npm run i18n:check`, `npm run test:unit` in CI); manual locale check by the maintainer 2026-11-27 | Dependency moved from Phase 0 to WP-0.3 by the maintainer on 2026-11-27: the UI needs only the thin shell, not the WP-0.6 ORT gate |
| 7.2 | Done | [SPEC-0014](../specs/SPEC-0014-desktop-experience.md) v0.2 R10–R15: `apps/desktop/src/theme/` (two semantic token sets, System/Light/Dark preference, native theme and background sync), `scripts/check-theme.mjs` (`npm run theme:check`: WCAG 2.2 AA text and non-text pairs in both themes, run in CI), `tests/unit/theme.test.ts` and `theme-check.test.ts`; frontend gzip +2.8 kB; [PR #17](https://github.com/bgeneto/seeky/pull/17); commits: `git log --grep "WP-7.2"` | Merged on the maintainer's go-ahead after the native titlebar/startup-flash check on `tauri dev`; WP-7.3–WP-7.9 await SPEC-0014 v2 |
| 7.3 | In progress | SPEC-0014 v2 R18-R30; the progressive UI is merged ([PR #102](https://github.com/bgeneto/seeky/pull/102)): typed session client, identity-preserving reducer, four emissions, stale/duplicate/terminal discard, cancel/supersede, keyboard-first list, 105 unit tests plus the i18n/theme/build/format checks; `search_documents` is retired from the search view. | R27 is **Implemented** ([PR #125](https://github.com/bgeneto/seeky/pull/125)): the typed terminal `SessionFailure` is parsed once, mapped to five typed causes, rendered as one localized error while the last list stays, a retry reuses the last query, and `Completed`/`Cancelled`/`Superseded` stay error-free; stale or duplicate terminal messages are discarded (`search-failure.test.ts`, `api-session-message.test.ts`, plus controller/store tests; 221 unit tests, build/format/i18n/theme green). The DOM-level rows marked in the spec are WP-7.8; the P-UI timings and the §6.4 reference-machine matrix are not measured, so the WP stays In progress. |
| 7.4 | In progress | SPEC-0014 v2 R31-R36; the Folders/index view is merged ([PR #104](https://github.com/bgeneto/seeky/pull/104)): roots/watching, per-root coverage, lexical-first availability, first-run progress, lane status with Pause/Full speed, reindex, health counts, pure model tests. | The six shell projections are merged ([PR #103](https://github.com/bgeneto/seeky/pull/103)). `index-event` stays Open (D-0106). The [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md) confirmed pause persistence, resume, search during indexing, and Full speed entry and reset. Semantic not ready shows 0% (F2). AC loss, controlled throughput, active provisioning checks, and the blocked R61 repair surface remain open. |
| 7.5 | In progress | SPEC-0014 v2 R37-R41; merged ([PR #110](https://github.com/bgeneto/seeky/pull/110)): `apps/desktop/src/search/filters.ts` (draft -> `MetadataFilter`: normalised extensions, UTC day bounds, binary bytes, POSIX root-relative folder), `FilterBar.tsx` (native controls, removable chips, linked inline errors, `FilterReport` copy), controller/store validation and the `MetadataUnavailable` remove path; 23 filter tests plus the full frontend suite (128 unit tests), `npm run build`, `format:check`, `i18n:check`, `theme:check`. | The DOM-level rows `chip_remove_is_keyboard_reachable` and `filter_errors_are_announced_and_linked` stay with WP-7.8; the [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md) passed all four predicate types, inline validation, unavailable-filter removal, keyboard removal, and restart reset. The shown count disagreed with the list and the date and size fields need layout and locale fixes (F3, F6). |
| 7.6 | In progress | SPEC-0014 v2 R42-R48; merged ([PR #122](https://github.com/bgeneto/seeky/pull/122)): the Settings view reads `config_snapshot` once, keeps model/path internals behind one explicit reveal, shows the code-indexing default (Off, no control), optional packs from `get_capabilities`, the privacy statement, and an `Advanced diagnostics` disclosure with `get_provider_diagnostics` plus the deduped `provider-diagnostics` channel; provider rows localize every state/refusal key, the policy change applies to new sessions, the GPU tier offer is one per session. 193 unit tests, build/format/i18n/theme green. | Engine and shell surfaces landed ([PR #141](https://github.com/bgeneto/seeky/pull/141)): `get_notices`; optional-pack size and licence on `get_capabilities`; `get_code_indexing` / `set_code_indexing` (off by default; on enqueues background jobs and off removes the entries); `set_provider_policy` for Auto/Cpu/WebGpu with no WebGPU execution provider; provider diagnostics with state, driver version, and library bytes; `dismiss_webgpu_pack_offer` plus reset; `set_use_gpu_for_background_indexing` persisted only. Tests: `code_indexing_defaults_off`, `enabling_code_indexing_enqueues_background_jobs`, `disabling_code_indexing_removes_the_entries`, `set_provider_policy_applies_without_restart_and_does_not_register_webgpu`, `set_use_gpu_for_background_indexing_persists_only`, `dismiss_webgpu_pack_offer_persists_and_resets`, `get_notices_forwards_the_provisioner_document`, `optional_packs_are_on_the_capabilities_projection_and_off_by_default`. The Settings screen for notices, pack size and licence, the provider list, offer dismissal and reset, and the source-code control is in [PR #144](https://github.com/bgeneto/seeky/pull/144). The post-1.0 GPU-tier install confirmation stays blocked. The manual two-theme/two-locale check is queued. |
| 7.7 | In progress | SPEC-0014 v2 R49-R52; merged ([PR #114](https://github.com/bgeneto/seeky/pull/114)): `apps/desktop/src/preview/{segments,locator,PreviewPane}` render the snippet's UTF-8 highlight ranges as text plus `<mark>` without HTML, align by hit identity across emissions, localize locator labels per kind, and split `open_document` from `reveal_document`; 20 preview tests plus the full frontend suite (144 unit tests), `build`, `format:check`, `i18n:check`, `theme:check`. | The [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md) passed highlight alignment, composed and decomposed accents, truncation markers, and file actions. Page, sheet/cell, and line labels were absent. Clearing the query left the old preview open (F4–F5). Reranked reorder remains unverified. The DOM-level rows are WP-7.8. "Open at locator" is offered for no format yet (no tested shell mechanism). |
| 7.8 | In progress | SPEC-0014 v2 R53-R56; merged ([PR #119](https://github.com/bgeneto/seeky/pull/119)): one typed `DesktopApi` over an injectable transport (`src/api/`), no view/hook calls Tauri directly, the WP-7.8 harness and fake transport, component tests for every row WP-7.3/7.4/7.5/7.7 deferred here (`chip_remove_is_keyboard_reachable`, `filter_errors_are_announced_and_linked`, `no_markup_is_injected_by_the_preview`, focus/scroll/reorder), and a dormant WebDriver smoke suite (`SEEKY_E2E=1`); 166 unit tests, build/format/i18n/theme green. | R53 projection commands join in WP-7.4/WP-7.6; the E2E needs a display runner and `tauri-driver`; the manual two-theme check remains. |
| 7.9 | In progress | SPEC-0014 v2 R57-R60; merged ([PR #124](https://github.com/bgeneto/seeky/pull/124)): a strict CSP (§4.15 minimum, no `unsafe-eval`, no inline script, dev server isolated in `devCsp`) with config-parsing tests, the WCAG 2.2 AA baseline (heading outline, polite live region, visible focus, ≥24 px targets, reduced motion), keyboard/error recovery (invalid filter, failed session, busy retry), and the en/pt + two-theme closure (69 text + 26 non-text pairs); 206 unit tests, build/format/i18n/theme green. | The §6.4 manual verification (real webview CSP, focus ring both themes, screen-reader announcements, reduced motion, full contrast matrix) is queued; until then the row stays In progress and R57-R60 are Implemented, not Verified. |
| 7.10 | In progress | [ADR-0045](../adr/0045-local-search-history.md). SPEC-0002 R50–R60 and SPEC-0014 R72–R79 Accepted (delegated: llm:grok@2026-11-30, ADR-0029). Engine and store landed ([PR #146](https://github.com/bgeneto/seeky/pull/146)): record, list, delete, clear, 180-day and 1,000-entry retention, and unrecoverable deletion. | The History screen and its shell wiring in the Search view remain (SPEC-0014 R72–R79). |
| 7.11 | Cancelled | ADR-0053 supersedes ADR-0050: the CUDA Settings row is replaced by WP-7.12. | — |
| 7.12 | In progress | The Settings pack row shows download size, MIT licence, install/remove, the in-flight state, and the restart notice; `WebGPU` is in the provider selector when available; en/pt keys and 259 UI tests are green. | Remaining: the manual two-theme/two-locale check, the background-indexing switch, and byte-level progress events. |
| 8.1 | Not started | — | — |
| 8.2 | In progress | [PR #131](https://github.com/bgeneto/seeky/pull/131): crash injection at `before_commit`, `after_sqlite_commit` and `sqlite_full` with reopen judged by `quick_check`, `integrity_check`, `foreign_key_check`, the FTS5 integrity check and an orphan-passage scan; recovery is idempotent across two opens; idle maintenance (`wal_checkpoint(TRUNCATE)` + `VACUUM`) keeps rows and lexical entries; a deterministic watcher-churn soak harness (`SEEKY_SOAK_MINUTES` scales 12 -> 4320) checks convergence, search safety and restart survival. | The accelerated 4,320-minute soak passes (`dabf7f5`, 61.9 s) and F-3 is Closed (`open_refuses_a_truncated_database`; audit A17). The wall-clock 72 h run stays in the PERF QUEUE. The 20-39 character label is fixed ([PR #137](https://github.com/bgeneto/seeky/pull/137)): `NoChunks` maps to `Empty`, and `short_well_formed_document_is_empty_not_corrupt` covers it. |
| 8.3 | Not started | — | — |
| 8.4 | In progress | [PR #131](https://github.com/bgeneto/seeky/pull/131) and [`docs/validation/h1-security-review.md`](../validation/h1-security-review.md): a real fuzz session (nine families, 100 s each, 808,548 executions, 0.25 CPU-hours, no finding), `cargo deny` clean, path-handling tests (canonical roots, a symlinked directory inside a root never leaks an outside file), the WP-7.9 CSP, and the asset-loading review. | SPEC-0008-R12 stays Open. The scheduled soak in [`results/2026-11-30-fuzz-budget/report.md`](../benchmarks/results/2026-11-30-fuzz-budget/report.md) (run `46430144448`) is 0.100278 CPU-hours per family, 0.84% of 12 h, with no crash. F-2 and F-3 are Closed (`dabf7f5`; audit A16/A17). F-1 is Closed by ADR-0052 (D-0147: UNC/device roots refused before canonicalizing with `EngineError::NetworkRoot` and a localized message; `unc_root_is_refused`, `device_root_is_refused`, `index_path_refuses_a_network_root`, `local_root_still_accepted`; [PR #139](https://github.com/bgeneto/seeky/pull/139)). The 20-39 character label is fixed in [PR #137](https://github.com/bgeneto/seeky/pull/137). |
| 8.5 | Not started | — | — |
| 9.1 | In progress | SPEC-0015 R1, R2, R5-R12, R14, R16: explicit per-platform Tauri targets (msi/nsis, dmg, appimage/deb), no version literal, WebView2 skip, PDFium staging; `tools/seeky-release` emits canonical `release.json`/`SHA256SUMS` with per-build reproducibility fields and signature **states only** (`unsigned` + reason or `signed` + identity/timestamp/notarized/expiry); real Windows bundles are MSI 11,186,176 B and NSIS 8,123,921 B, both under D1; [PR #75](https://github.com/bgeneto/seeky/pull/75) | macOS/Linux/Windows-arm64 are configured but unmeasured (no pinned runner). R17/R29 need the release trust helper (added in PR #76 via `seeky-provision` `release_trust`) wired into the checklist. Signing/notarization/publish remain `[human]`; nothing is published. |
| 9.2 | In progress | SPEC-0015 R22-R32/R34: `seeky-release checklist` evaluates committed evidence and writes a deterministic `checklist.json` in §5.4 order — CI, artifacts/digests, provenance, rebuild, S1-S6/I1-I5/R1-R6/D1/D2 (D2 350 MB, ADR-0037), Q1-Q7, licences/notices, advisories, manifest via the Rust trust helper, secrets/privacy, en/pt notes, optional packs — failing closed on stale thresholds, missing digests, undeclared signatures, path/secret leaks, or a non-green commit; 30 tests; synthetic conformance report in [`benchmarks/results/2026-11-29-release/checklist.md`](../benchmarks/results/2026-11-29-release/checklist.md); [PR #90](https://github.com/bgeneto/seeky/pull/90) | Remaining: a real release run with pinned-runner artifacts and a maintainer-signed manifest (R33 publish stays `[human]`); the CI job text is in the PR. No budget value changed. |
| 9.3 | Done | User guides in English and European Portuguese: `docs/user/` getting started, privacy, and troubleshooting, stating what is shipped and marking provisioning UI, OCR, reranking, and the visual pack as planned with their WPs; [PR #71](https://github.com/bgeneto/seeky/pull/71) | The pt UI catalog variant may differ from the pt-PT guide labels; the guide says so. No installer or release artifact claim is made. |
| 9.4 | In progress | Per-platform unsigned bundles measured ([PR #109](https://github.com/bgeneto/seeky/pull/109)): Windows x64 MSI 11,599,872 B / NSIS 8,408,055 B, macOS arm64 10,094,006 B / x64 10,818,142 B, Linux deb 12,021,262 B all pass D1 (25,000,000 B); the AppImage is 89,856,504 B and misses D1 because linuxdeploy bundles the webkit/GTK closure. Evidence in [2026-11-30-distribution](../benchmarks/results/2026-11-30-distribution/summary.md); no budget, matrix, or signing change. | Remaining: the AppImage D1 decision (exclude libs + declare runtime deps by ADR, drop AppImage, or a per-format budget), Windows ARM64 unmeasured, R11 rebuild equality (two dispatches of one commit), and the Linux glibc floor (24.04 vs the provisional 22.04 minimum). |
| 10.1 | Not started | — | — |
| 10.2 | Not started | — | — |
| 10.3 | Not started | — | — |
| 10.4 | Not started | — | — |
| 10.5 | Not started | — | — |
| 10.6 | Not started | — | — |
| 10.7 | Not started | — | — |
| 10.8 | Not started | — | — |

## 16. Immediate next actions

### Morning report (2026-11-30, final)

- **Decisions on `dev` (ADR-0047):** 1.0 confirms on the full `sdc-v2` dev split; `test` stays sealed; no held-out confirmation (D-0139).
- **sdc-v2:** 264 dev / 360 test, `pool_unjudged: 0`; 96 dev queries excluded with reasons (D-0133) and 2,313 pairs completed from the reviewer's verdict (D-0134).
- **B0:** PoC hybrid 34.19 vs BM25 28.98 (+5.20 [+2.18, +8.39]), dense-only 33.34; 226 evaluated queries, unjudged 0.00-0.33 %; 38 code-enabled and 18 filtered queries disclosed.
- **Q1:** identifier repair +11.48 [+7.82, +15.26] (exact_identifier +17.72, Recall@100 a tie); the MMR/fusion candidates were refused by the short-list guard, so their defaults stay (D-0138).
- **Stage C / ADR-0048:** the stack weighs 45.66 on dev; `bekko-a8m` is final (no challenger dev evidence; Stage B favored it); the non-Latin slice (n=11) -4.89 is disclosed; no held-out confirmation.
- **L1:** analyzer routing merged; the BM25 k1/b query carrier with a typed refusal for unsupported forms (ADR-0046 accepted, SPEC-0006 v0.5).
- **Q3:** reranker construction, cache and fail-open; the MIT hs-rerank-1 pack is optional and outside D2; default off pending Q6/S6.
- **H1:** crash injection, integrity checks, idle maintenance, and the accelerated soak pass. F-2 and F-3 are Closed (A16/A17, `dabf7f5`). F-1 is Closed (ADR-0052, A15). The scheduled soak is 0.100278 CPU-hours per family (run `46430144448`), so R12 stays Open. The 20-39 character `NoChunks` label is fixed in [PR #137](https://github.com/bgeneto/seeky/pull/137).
- **U1 / E1:** WP-7.6, WP-7.9 and R27 merged (221 UI tests); generation lease, path-free provision snapshot and the `provision-http` CI job.
- **PERF QUEUE:** `sdc-m` generated and verified (`cdd269a3...`); the timed S/I/R runs await a quiet window.
- **Blocked (maintainer):** the first asset publish from the maintainer's machine (D-0146), the manual UI matrices, and the Q6/S6 reranker run. R63 is decided (D-0148) and is agent work; F-1 is Closed (ADR-0052).

Kept current by the commit that completes or changes an action: remove
finished items and add the next ones, so this list never points at done work.

### After the Q1 re-run (2026-11-30)

- **New-index dev pool refresh (Q2 blocker, D-0151):** the apparent
  `sdc-v2` dev `cross_language` drop on the 8,110-document index
  (45.07 → 24.63, −20.44 [−31.37, −11.09]) is **pooling bias**, not a retrieval
  regression: 87/210 top-10 results (41.4%) are newly extracted `.epub`/`.odt`/
  `.rtf`/`.eml` documents unjudged in `sdc-v2` (linear-gain condensed nDCG@10 is
  45.07 old vs 44.96 new v1). Refresh/extend the `dev` judgment pool on the
  8,110-document index (ADR-0026) and re-evaluate same-index Q1/Q2 before
  deciding whether a cross-lingual route is needed. Evidence:
  [`2026-11-30-q1-candidates/report.md`](../benchmarks/results/2026-11-30-q1-candidates/report.md) §6.1.
- **Chunking pair:** the 256/32 control is measured (49.72 / cross 16.36 vs
  384/48's 52.62 / 24.63); the ADR-0033 target does not win, so 384/48 stays
  and the pair is closed. The 1,200/200 control ties 384/48 and neither is the
  cross-lingual cause.
- **Wall-clock soak:** the accelerated 4,320-minute run passes; the calendar
  72 h run remains a PERF QUEUE item.

### Windows desktop validation follow-up (2026-12-01)

- Restore query input in `tauri dev` first (F1), then fix the coverage,
  filter counts and fields, stale search and preview state, locators, Settings
  contrast, and WebView query suggestions. The [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md)
  gives reproduction and acceptance checks for F1–F8.
- Repeat the affected native checks after the fixes. Close each WP after
  its own §6.4 checks pass. WP-7.4 still needs provisioning and AC-loss
  evidence. WP-7.7 still needs the reranked-reorder check.

### Maintainer queue (ADR-0029)

| Item | Options | Recommendation | Unblocks |
|---|---|---|---|

Only the hard stops of ADR-0029 decision 5 wait here; agents keep working on
everything else. Each item gives the question, the options, a
recommendation, and what it unlocks. Agent decisions made in place of the
maintainer are in the [decision log](decision-log.md).

| Item | Options | Recommendation | Unlocks |
|---|---|---|---|
| Let the orchestrator run `gh pr merge` without a prompt (Claude Code permission settings) | approved 2026-11-29 | maintainer adds the allow rule to the Claude Code settings (agents may not change their own permissions) | Unattended merges |
| WP-1.8: make `Smoke gate (WP-1.8)` a required check (repository settings; the `smoke-rebaseline` label now exists) | do it; leave optional | do it | WP-1.8 Done |
| WP-1.8 config-hash re-baseline for ADR-0051 (MMR off changes the schema-2 ranking config hash to `0365e03e…`) | the next PR carries `smoke-rebaseline: ADR-0051`; maintainer applies the `smoke-rebaseline` label | apply once | the smoke gate stays green with the new default |
| R19 coverage-poll gate on T1/`sdc-m` (100k passages, one root, p95 <= 5 ms; dev machine 2.1 ms is not a claim) | run with WP-1.7 quiet window; use CI runner | schedule with the WP-1.7 window | WP-6.3 R19 Verified |
| WP-9.4 AppImage D1: 89,856,504 B vs 25 MB (linuxdeploy bundles the webkit/GTK closure) | exclude libs + declare runtime deps (ADR), drop AppImage (R1 change), or per-format budget (ADR) | exclusion + runtime deps preserves the format | WP-9.4 D1 |
| WP-9.4 Linux glibc floor: building on 24.04 raises it above the provisional Ubuntu 22.04 minimum | pin ubuntu-22.04 in the release workflow, or change SPEC-0015 4.1 by ADR | pin 22.04 | release compatibility |
| First asset publish (SPEC-0013 v0.5 R32, [ADR-0042](../adr/0042-pinned-asset-manifest-on-github-releases.md): no key, no bucket) | D-0146: the licence text is confirmed. The maintainer runs `cargo run -p seeky-publish --bin seeky-publish -- --store gh` from their machine for `stable-2026.12.01`, publishes the draft `assets-stable-2026.12.01` release, and merges the manifest PR. For later manifests (D-0156), the `publish-assets` workflow runs: (a) trigger it; it rebuilds every file from the `pack.json` recipes at pinned upstream revisions, refuses any byte the manifest does not pin, and uploads the content-addressed files to a draft `assets-<manifest_id>` release with `GITHUB_TOKEN` (an asset without a recipe is still published locally); (b) publish that draft release; (c) open and merge the manifest PR from the `pinned-manifest` artifact after the assets are public | perform the first publish, then once per manifest | Semantic search without `SEEKY_MODEL_DIR`, WP-6.4, WP-6.6 |
| Confirm the `bekko-a8m` licence text ([ADR-0043](../adr/0043-default-text-embedding-model.md)) | confirmed 2026-11-30 (D-0146): the pack's `LICENSE.txt` reproduces the MIT text with the upstream attribution | done | the publish step above |
| WP-7.4 Full speed on AC loss (SPEC-0007 R5) | use a Windows laptop with a battery and a live indexing backlog | disconnect AC during Full speed and verify that Default returns | WP-7.4 manual battery evidence |
| WP-7.6 missing surfaces: get_notices, pack size/licence + R64 transport, an index.code_indexing accessor/setter, a persisted GpuTierOffered dismissal, providers: ProviderAvailability[], set_provider_policy | add them to the shell/engine projections, then the UI | sequence after the wave | WP-7.6 Done |
| WP-6.6 (clean VMs) | provide VMs; defer | defer until Phase 6 | WP-6.6 only (WP-5.2–5.6 are post-1.0, ADR-0038) |
| WP-5.11 WebGPU gate on this workstation's GPU (parity, ≥ 2× indexing, S5, R6, peak RSS/VRAM) | run it after WP-5.10/WP-6.8; Linux/macOS rows need their hardware lanes | schedule with the wave | WebGPU pack offered in 1.0 |

1. Maintainer reviews and accepts this plan (the
   [vision](../product/vision.md) and ADR-0015 to ADR-0023 are Accepted).
2. WP-0.6 (ORT validation gate): the K1–K4 report is committed
   (`docs/benchmarks/results/2026-11-27-ort-gate/summary.md`) and gate H5 is
   decided (2026-11-27); [ADR-0027](../adr/0027-progressive-reranking-budget.md)
   is Accepted (progressive reranking, S6 ≤ 1.5 s p95, depth set by WP-4.8).
   Retest the NPU (K3) when ORT ships a newer OpenVINO EP or the NPU driver
   updates.
3. The **SPEC-0002 v1.1 evaluation extension** is Accepted (2026-11-27), so
   WP-1.6 (`seeky-bench perf`) is Done. Gate H3 is approved (2026-11-27:
   `T1-emulated`, CPUs `0-7`, `12 GiB` Job Object, High Performance) and
   WP-1.7's `perf --queries-file` + launcher merged ([PR #24](https://github.com/bgeneto/seeky/pull/24),
   `docs/benchmarks/wp17-perf-runbook.md`); the timed `sdc-s` series ran in a
   verified quiet window on 2026-11-29 ([report](../benchmarks/results/2026-11-30-baseline-b0/report.md)). SPEC-0003 and SPEC-0004 are Accepted
   with maintainer pre-approval in /goal.
4. WP-1.1 (`seeky-eval`), WP-1.3, and WP-1.5 (11 public datasets, including
   constructed mMARCO `pt↔en` pairs, MIRACL-es, and Quati-pt) are Done. WP-1.2
   is in progress. WP-1.4 draft queries and candidate judgments merged
   ([PR #20](https://github.com/bgeneto/seeky/pull/20)): a deterministic tool
   for the template-faithful categories and the local Qwen3-0.6B model for
   semantic paraphrase and pt<->en pairs; all 732 records remain unverified
   drafts. `sdc-smoke-v1` is verified (Opus first pass, google-neon second
   pass), frozen, and published. The full `sdc-v1` first H6 pass is merged
   ([PR #28](https://github.com/bgeneto/seeky/pull/28)): 405 of 732 queries
   verified; C1–C4 are done, the second H6 pass (deepseek-flash) is applied,
   and `sdc-v1` is published at `bench/qrels/sdc/sdc-v1/` (720 queries,
   360 dev / 360 test; WP-1.4 Done). Its depth-20 run pool is `sdc-v2`
   (SPEC-0004 0.8 §5.6, R24 Open). Every ranking-quality decision waits on
   it — Q1/Q2/Q3, the SDC-based Stage B/C bake-offs (WP-2.6, WP-2.10), and
   Phase 4 fusion/rerank choices — because 82-89 % of B0 top-20 results are
   unjudged on `sdc-v1` dev. Plan (decision log D-0104): the dev pool of
   BM25-only, the PoC hybrid (post-mtime runs) and dense-only (re-run on the
   post-mtime index) is drafted by Inkling-2-Mini through `tools/pool-drafter`
   into `bench/qrels/sdc/pool-drafts/sdc-v2/dev/` (read its
   `draft-summary.json` for completeness), then reviewed by a hosted model of
   another family into `bench/qrels/sdc/reviews/`, then assembled and
   published as `sdc-v2`. The `test` pool follows WP-3.4, with dense-only
   added to the panel. A judged-only secondary metric (condensed-list
   nDCG@10) waits on a SPEC-0003 amendment (D-0105).
5. WP-1.8: runner PDFium (`chromium/8179`, Apache-2.0, SHA-256), OCR-absent
   policy until WP-3.8, and the ADR-gated `--allow-config-change` re-baseline
   path are merged ([PR #23](https://github.com/bgeneto/seeky/pull/23),
   `docs/benchmarks/smoke-gate-activation.md`). `sdc-smoke-v1` is published and
   the gate has run green on real PRs (#43, #44, #47); the `smoke-rebaseline`
   label exists. Only the required-check step remains, and it is a repository
   policy change (branch protection) left to the maintainer (decision log
   D-0013). The first active run exposed a checkout-name artifact: the filename
   channel matches the absolute path, so `baseline` vs `candidate` adds ~0.04
   points of noise on Portuguese queries (decision log D-0006). The default
   matcher still scans the absolute path after WP-2.8; make it root-relative in
   a WP-2.8 follow-up or normalize the gate's checkout names; do not widen the
   threshold.
6. UX track: SPEC-0014 v1 is complete (WP-7.1 and WP-7.2 Done). SPEC-0014 v2
   is Accepted (0.4). Continue with the corrections and remaining §6.4 checks
   in the [Windows desktop validation](../validation/2026-12-01-desktop-manual-validation.md).
7. Phase 2: gate H7 is complete. SPEC-0006 v0.2 and
   [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md) v1.0
   are Accepted (2026-11-28; Option A for Q1–Q5, manifest `model.json`).
   The Phase 2 wave-1 briefs are committed in
   [`agent-briefs.md`](agent-briefs.md) §7 (2026-11-28). WP-2.1 is merged
   ([PR #35](https://github.com/bgeneto/seeky/pull/35)): SPEC-0005 R1–R19
   Implemented, the PoC hardcoding and Gety discovery removed, and
   `golden_hybrid_cpu` passes at 1e-6. WP-2.2 is merged
   ([PR #34](https://github.com/bgeneto/seeky/pull/34),
   [PR #36](https://github.com/bgeneto/seeky/pull/36)): R24–R30 Implemented,
   including the R28 cross-language contract and the Stage B/C
   `bakeoff deploy|confirm` path; no model is selected and no result is
   Verified. WP-2.4 is merged
   ([PR #37](https://github.com/bgeneto/seeky/pull/37)): SPEC-0006 R1-R19
   Implemented (schema v2, PoC migration dropping the unknown-space vectors,
   writer actor, WAL readers/snapshots, crash/outbox/disk handling), the
   goldens are unchanged, and the full hw-tests matrix is green. WP-2.5
   (index traits) is merged ([PR #39](https://github.com/bgeneto/seeky/pull/39)):
   SPEC-0006 R20–R24 Implemented, the `LexicalIndex`/`FilenameIndex`/
   `VectorIndex` adapters sit behind the traits, the PoC `SearchStore` is gone,
   and `seeky-search` has no store/SQL dependency. WP-2.13 is merged
   ([PR #40](https://github.com/bgeneto/seeky/pull/40)): SPEC-0005 R20–R23 and
   SPEC-0006 R25–R30 Implemented (vision contracts and lazy residency,
   manifest-driven image preprocessing, channels/`visual_units`, per-modality
   instances, rank-only N-ranking fusion), with the text path and goldens
   unchanged. WP-2.6's Stage 0 paper screen and Stage A quality screen are
   running (ten candidates on the pinned `mldr-pt` and `beir-scifact` dev
   slices; Stage B/C await T1/T1-emulated). WP-2.7 (lexical) is In progress
   (Stage A report, ADR-0030 Proposed, Stage B/T1 pending); WP-2.8 (filename)
   is In progress (Stage A report, ADR-0031 Proposed, Stage B/T1 pending);
   WP-2.11 OCR Stage 0/CPU Stage A is done (GPU tier pending); WP-2.9/WP-2.10/
   WP-2.12 follow WP-2.6. The SDC dev Stage A export is the
   benchmark lane's input before WP-2.6's SDC screen (decision log D-0003);
   accelerator provider metadata follows Phase 5. The orchestrator starts each
   lane when its dependencies are merged.
8. Phase 3: SPEC-0007 v0.4 and SPEC-0008 v0.3 are Accepted under ADR-0029
   (D-0017); WP-3.1 (jobs, scheduler, governor) is merged and In progress;
   WP-3.4's engine wiring is merged (ADR-0044), with the T1 report, PDFium,
   `hybrid-cpu`, the smoke re-baseline and R16 in its §15.3 row. All written specs (SPEC-0007 to
   SPEC-0015) are Accepted; WP-3.8 waits on the five SPEC-0009 amendments.
   Phase 2 still owes WP-2.6 Stage B/C, WP-2.9 (running), WP-2.10 (running),
   and WP-2.12.
   Decide whether the lexical smoke gate should extract PDFs or be documented
   as PDF-free before WP-2.12 (D-0018).
9. Gate Q4 is redefined by [ADR-0036](../adr/0036-q4-gate-counts-collapsible-duplicates.md)
   (maintainer decision, D-0077): collapsible duplicate rate@10 ≤ 5 % with
   family Recall@10 not lower. Implement SPEC-0003-R33 in `seeky-eval` (the
   two metrics and their reference tests) before WP-4.12 measures Q4; record
   WP-4.5 when [PR #81](https://github.com/bgeneto/seeky/pull/81) merges.
10. Maintainer decisions of 2026-11-29: D2 is 350 MB
    ([ADR-0037](../adr/0037-d2-default-download-350-mb.md), D-0080); 1.0 ships
    CPU-only and WP-5.2–5.6 are post-1.0
    ([ADR-0038](../adr/0038-release-1-0-cpu-only-npu-deferred.md), D-0081);
    execution-provider library sizes are measured on T1 and get a budget row by
    ADR (D-0082). Agent task: report the GPU-tier EP libraries per platform
    under `docs/benchmarks/results/<date>-ep-sizes/`, then propose the ADR.
11. Maintainer direction of 2026-11-30: 1.0 offers an opt-in **WebGPU**
    acceleration pack that runs the same default models on Windows x64, Linux
    x64, and macOS arm64; the MIT plugin is a normal Seeky asset, and CUDA is
    removed ([ADR-0053](../adr/0053-webgpu-replaces-cuda.md), D-0157–D-0159).
    Orchestrator: run the WebGPU wave in
    [`agent-briefs.md`](agent-briefs.md) §10 — WG1 (spec revisions, done), WG2
    (WP-5.10), WG3 (WP-6.8), WG4 (WP-7.12), and WG5 (WP-5.11 gate report on
    this workstation's GPU; Linux/macOS rows when the lanes exist).
12. Wave N runs alongside the WebGPU wave
    ([`agent-briefs.md`](agent-briefs.md) §11, one path-ownership table for
    both): OCR wiring WP-3.8 (N1a engine, N1b rasterization, N1c scheduling,
    N1d pack entry and switch, N1e Stage B/C on `dev`), the WP-7.6 engine and
    shell surfaces and Settings completion (N2a, N2b), search history
    WP-7.10 (N3a spec addenda, N3b engine/store, N3c UI), and hardening
    findings F-2/F-3 plus the fuzz-budget evidence (N4). Start now: CU1,
    N1a, N1b, N2a, N4.
