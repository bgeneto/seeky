# SPEC-0002 — Engine API (v1 headless; v1.1 evaluation extension; v2 progressive search; search history)

| Field | Value |
|---|---|
| Status | Implemented (v1, v1.1; §5.5 amended in v1.2); v2 Accepted (delegated: llm:deepseek-flash@2026-11-29, ADR-0029); v2.1 Accepted (delegated: llm:deepseek-flash@2026-11-30, ADR-0029); §11 search-history addendum Accepted (delegated: llm:grok@2026-11-30, 2026-11-30, ADR-0029; R53 amended in v0.14 for ADR-0080 deduplication, maintainer directive 2026-12-07); v0.13 adds §12 (R61–R62, the single-slot `Refined` handoff of API v2.2) with plan `2026-12-06-performance-auto-storage-and-bench-hardening`, both rows `Implemented`; v0.15 adds §13 (R63–R66, preview rendering, neighbor-passage text context, and normalized PDF highlight boxes per ADR-0084, plan `2026-12-06-preview-rendering-and-highlights`), `Implemented`; v0.16 amends R64 and adds R67 (Markdown/HTML bounded source preview and HTML sanitization + highlight injection per ADR-0088, plan `2026-12-08-markdown-and-html-preview`), `Implemented`; v0.17 amends R67 (bounded local sibling CSS/raster inlining, typographic fallback, and `external_resources_blocked` on `PreviewHtml`, plan `2026-12-08-html-preview-local-assets-and-notice`), `Implemented`; v0.18 amends R64 and adds R68 (structured Office/ODF preview per ADR-0089, plan `2026-12-08-structured-office-and-odf-preview`), `Implemented` |
| Version | 0.29 (plan `2026-12-26-rebuild-damaged-index`, step S1.1, 2026-12-27, [ADR-0122](../adr/0122-a-damaged-index-is-rebuilt-on-request.md): amends R57, §4.2, §11.2, and §11.7 Q2 for the rebuild of a damaged index), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.28 (plan `2026-12-25-search-ranking`, step S8.5, [ADR-0118](../adr/0118-two-options-that-gain-nothing-leave.md): the stages `Length` and `Diversify` leave: R30, §10.4.4, §10.5.2), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.27 (plan `2026-12-25-search-ranking`, step S6.1, [ADR-0112](../adr/0112-equal-passages-take-one-place.md): R82 and R83, speed; amends R17, R31, R32, R34, §9.5.1, §10.5.2 to §10.5.4, and §10.6.2), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.26 (plan `2026-12-25-search-ranking`, step S4.11: the order of R18 is that of the one score, and `words` and `why` are in every update, R79), under ADR-0110; 0.25 (plan `2026-12-25-search-ranking`, step S4.1, [ADR-0110](../adr/0110-one-relevance-score.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.24 (plan `2026-12-25-search-ranking`, step S5.1, [ADR-0111](../adr/0111-the-screen-says-what-happened.md): R77 to R81, amends R30, R39, R67), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.23 (plan `2026-12-25-search-ranking`, step S3.1, [ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.22 (v0.22: a result can be a file and names its copies, a search knows the offset of the caller from UTC and says which index did not answer, [ADR-0106](../adr/0106-every-file-can-be-found.md): amends R25, R41, R61, R70, §9.4.1, §10.5.9, adds R71 to R74, plan `2026-12-25-search-ranking`, step S2.1, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); v0.21: §9.5.1 names the depths of R17, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); v0.20: one search, [ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md): amends R3, R4, R17, R25, R41 and §5.5, adds R69 and R70, plan `2026-12-25-search-ranking`, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-25, ADR-0029); v0.19 amends R14, R48 and R55: one deadline for the exit, [ADR-0099](../adr/0099-an-exit-has-a-limit.md), plan `2026-12-23-bounded-fts-merge`, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029); API v1; v1.1 evaluation extension implemented by WP-1.2; §5.5 golden-baseline clause added 2026-11-29; API v2 progressive search accepted for WP-4.3; API v2.1 adds the terminal-failure transport; §11 Accepted adds local search history for WP-7.10; §4.3 adds `EngineError::NetworkRoot`, ADR-0052; §12 adds the API v2.2 single-slot `Refined` handoff, plan `2026-12-06-performance-auto-storage-and-bench-hardening`; v0.14 amends §11 R53 for full `(query, canonical filters)` search-history deduplication per [ADR-0080](../adr/0080-search-history-deduplication.md), plan `2026-12-07-search-history-dedup`; v0.15 adds §13 preview rendering and in-context highlights per [ADR-0084](../adr/0084-preview-rendering-boundary.md), plan `2026-12-06-preview-rendering-and-highlights`; v0.16 amends §13 R64 and adds R67 for Markdown and HTML visual preview per [ADR-0088](../adr/0088-markdown-and-html-preview.md), plan `2026-12-08-markdown-and-html-preview`; v0.17 amends R67 for bounded local sibling CSS/raster inlining, typographic fallback, and `PreviewHtml.external_resources_blocked`, plan `2026-12-08-html-preview-local-assets-and-notice`; v0.18 amends R64 and adds R68 for structured Office/ODF preview per [ADR-0089](../adr/0089-structured-office-and-odf-preview.md), plan `2026-12-08-structured-office-and-odf-preview`, accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation)) |
| Owner | Maintainer |
| Phase / work packages | Phase 0 — WP-0.2, WP-0.3; Phase 1 — prerequisite for WP-1.2, WP-1.6, and B0 (SPEC-0003 H1); Phase 4 — WP-4.3, and the API prerequisite for WP-7.3–WP-7.5, WP-7.7; Phase 7 — WP-7.10 (search history, §11) |
| Crates touched | `seeky-core`, `seeky-extract`, `seeky-infer`, `seeky-store`, `seeky-search`, `seeky-engine`, `seeky-desktop`; v1.1 adds no crate and no shell change; v2 adds session and update types to `seeky-core`, a progressive emission seam to `seeky-search`, session runner and config plumbing to `seeky-engine`, and three shell commands; v2.1 adds `SessionMessage`/`SessionFailure` to `seeky-engine`; §11 adds history types to `seeky-core`, the table and retention to `seeky-store`, the history methods to `seeky-engine`, and six narrow shell commands |
| Governing docs | [ADR-0003](../adr/0003-hybrid-retrieval-rrf.md); [ADR-0006](../adr/0006-narrow-webview-capabilities.md); [ADR-0015](../adr/0015-engine-first-architecture.md); [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md); [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0023](../adr/0023-multimodal-ready-engine.md); [ADR-0024](../adr/0024-source-code-indexing-opt-in.md); [ADR-0027](../adr/0027-progressive-reranking-budget.md); [ADR-0045](../adr/0045-local-search-history.md); [ADR-0080](../adr/0080-search-history-deduplication.md); [vision](../product/vision.md) P3, §4, §5.3; [architecture overview](../architecture/overview.md) §3, §4, §6; [retrieval engine](../architecture/retrieval-engine.md) §3, §6, §8, §10; [methodology](../benchmarks/methodology.md) §3.2, §5.1; [SPEC-0001](SPEC-0001-workspace-and-crate-boundaries.md); [SPEC-0003](SPEC-0003-evaluation-harness.md); [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) §4.2, §5.1, R2–R3, R6; [SPEC-0007](SPEC-0007-indexing-pipeline.md) §4.5; [SPEC-0010](SPEC-0010-ranking-pipeline.md) §4.3–§5.1; [SPEC-0011](SPEC-0011-snippet-engine.md) §4; [SPEC-0013](SPEC-0013-provisioning-and-distribution.md) §4.4; [conformance audit](../validation/poc-conformance-audit.md) A7–A9 |
| Benchmark gates | v1: None. Ranked output must be identical to the pre-extraction snapshot (R3, R4). v1.1: enables Q3 Recall@100 and the S1–S5 / query-embedding measurements for SPEC-0003 but defines and claims no budget. v2: claims S1, S2, S3, S4, and S6 for the progressive path and S5 for interference (§10.6.2); all provisional until the budgets ADR. §11: none. History does not change retrieval quality or the search latency budgets; the record call stays off the search path (R59) and is not an S*, I*, R*, D*, O*, V*, or Q* claim |

## 1. Problem and goal

All engine behavior lives behind Tauri commands in one crate, so nothing can be
tested or benchmarked headlessly, and the webview can ask the backend to open
any path with the OS default handler (audit A8).

API v1 extracts the PoC into the crates of SPEC-0001 behind one `Engine`
façade in `seeky-engine`, **without changing behavior**: same results, same
storage, same events, same UI. The Tauri shell becomes a thin adapter that
resolves Tauri paths, forwards events, and calls the engine. One deliberate
behavior change is in scope, the security fix for A8: files are opened by
document ID, never by a path from the webview.

Done means: a test can open an engine on a temporary directory, index a corpus,
and search it without Tauri; a golden test proves the ranked results match the
PoC; and the shell has no SQLite, model, or filesystem access of its own.

## 2. Scope

- **In:** the `Engine` API v1 and its types; moving PoC code per SPEC-0001
  §4.5; `thiserror` error types replacing `anyhow` in libraries; `tracing`
  spans per stage; the golden search test; the thin shell; opening files by
  document ID.
- **Out (kept as documented deviations, closed later):** progressive and
  cancellable multi-stage search, `subscribe`, `capabilities`, and
  `reindex(scope)` (API v2, WP-4.3); the concurrency model (one database mutex
  and one inference mutex, audit A7 → WP-2.1, WP-2.4, WP-3.1); vector parity
  and re-embedding on backend change (A5 → WP-2.1, WP-3.7); lexical-first
  indexing without a model (A6 → WP-3.2); hardcoded model constants and Gety
  discovery (WP-2.1); CSP (WP-7.9).

## 3. Requirements (EARS)

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0002-R1 | `seeky-engine` shall expose an `Engine` type whose methods (§4.2) cover every PoC command: status, roots, watching, backend selection and probing, indexing and its cancellation, search, document view, and document path resolution. | compile-time: the shell calls only these methods | Implemented (WP-0.3) |
| SPEC-0002-R2 | No public item of an engine crate shall take or return a Tauri type, and `Engine` shall be `Clone + Send + Sync`. | inspection; static assertion test `engine_is_send_sync_clone` | Implemented (WP-0.2) |
| SPEC-0002-R3 | When the golden corpus is indexed and the golden queries are run, the engine shall return, per query, the same ranked list (relative path, chunk start and end, page, matched channels, rank) as the committed baseline of the snapshot (§5.5), which holds the order of the application (ADR-0105), with scores equal within 1e-9 for the lexical-only run and 1e-6 for the hybrid run. | `seeky-engine` tests `golden_lexical` (hardware-free) and `golden_hybrid_cpu` (`hw-tests`) | Implemented (WP-0.2) |
| SPEC-0002-R4 | The first golden snapshot shall be captured on the PoC before any code moves, and committed with its corpus and query list. Each later baseline shall be captured by the same tests from the pipeline of R69. The number of the baseline, the same for both files, is the version of the pipeline (`PIPELINE_VERSION`): a commit that changes the order of the results for any index shall raise it, capture both files again, and name the ADR or the spec that decided the change (§5.5). A capture that changes the order under the same number shall be refused. | unit `a_capture_of_another_order_needs_a_new_version`; inspection of the commit that changes a golden file | Implemented (WP-0.2) |
| SPEC-0002-R5 | The shell shall keep every PoC command name, argument name, and JSON payload shape unchanged, except that `open_local_file(path)` is replaced by `open_document(id)`. | inspection; the React UI works with only the `open_document` call changed; `npm run build` | Implemented (WP-0.3) |
| SPEC-0002-R6 | When `open_document` is called with an ID that is not in the index, the shell shall return an error and open nothing. | integration test on `Engine::document_path` returning `None`; shell code review | Implemented (WP-0.3) |
| SPEC-0002-R7 | When `open_document` resolves a document whose extension is not in the open allowlist (§5.4), the shell shall reveal the file in the system file manager instead of opening it. | unit test of the allowlist function; manual check on Windows | Implemented (WP-0.3) |
| SPEC-0002-R8 | The shell shall not accept a filesystem path from the webview for any file action, and shall not depend on `rusqlite`, `ort`, `notify`, `walkdir`, or any extractor crate. | inspection; `cargo deny check bans` (SPEC-0001-R13) | Implemented (WP-0.3) |
| SPEC-0002-R9 | While indexing, the engine shall report progress and health through the `EngineEvents` sink with the PoC payloads, and the shell shall forward them as the Tauri events `index-progress` and `index-health` unchanged. | unit test with a recording sink; UI progress works | Implemented (WP-0.2) |
| SPEC-0002-R10 | When `cancel_indexing` is called during indexing, the running `index_path` call shall return a summary with `cancelled = true`, as in the PoC. | integration test `cancel_returns_cancelled_summary` | Implemented (WP-0.2) |
| SPEC-0002-R11 | While one `index_path` call runs, a second call shall wait for it to finish (PoC behavior); indexing shall never run twice concurrently. | integration test with two threads | Implemented (WP-0.2) |
| SPEC-0002-R12 | Engine library crates shall return `thiserror` errors; `Engine` methods shall return `Result<T, EngineError>` with the variants in §4.3, and the shell shall map them to strings with `Display`. | inspection; `cargo tree -i anyhow` (SPEC-0001-R18) | Implemented (WP-0.2) |
| SPEC-0002-R13 | The engine shall emit `tracing` spans for each stage named in §5.3, and shall not record document content or unredacted paths in span fields or log messages. | test with a capturing subscriber; review | Implemented (WP-0.2) |
| SPEC-0002-R14 | When `Engine::shutdown` is called, the engine shall stop all watchers and join its worker threads before returning, within the deadline of SPEC-0007-R67; a worker that has not ended by then is left behind, and the store takes no new work from it (v0.19, ADR-0099). | integration test: no watcher event is processed after shutdown | Implemented (WP-0.2) |
| SPEC-0002-R15 | Every PoC test shall exist and pass in its new crate, and the hardware-free suite shall need no Tauri runtime. | `cargo test --workspace`; `cargo test --workspace --features hw-tests -- --test-threads=1` | Implemented (WP-0.2) |
| SPEC-0002-R16 | When the engine opens, it shall resolve the database, model, NPU IR, and PDFium locations exactly as the PoC did, given the app-data directory and resource directory passed by the shell. | integration test on `EngineConfig::resolve`; the app opens an existing index | Implemented (WP-0.2; manual existing-index check pending) |

v1.1 adds SPEC-0002-R17–R25 in §9.3. Those rows are **Implemented (WP-1.2)**
and do not change, supersede, or renumber R1–R16. The maintainer accepted the
extension on 2026-11-27, and WP-1.2 implemented it.

v2 adds SPEC-0002-R26–R49 in §10.3. Those rows are **Open** until the
document is accepted and do not change, supersede, or renumber R1–R25. §1–§9
remain the binding v1/v1.1 contract; §10 is additive and is not implemented by
WP-4.3 now that it is Accepted.

§11 adds SPEC-0002-R50–R60 for local search history
([ADR-0045](../adr/0045-local-search-history.md), WP-7.10). Those rows are
**Draft** and do not change, supersede, or renumber R1–R49. R36 stays in force
for search sessions: `search`, `search_with`, and `start_search` still persist
nothing.

v0.13 adds SPEC-0002-R61–R62 in §12 for API v2.2, the single-slot `Refined`
handoff of the two-tier live search (plan
[`2026-12-06-performance-auto-storage-and-bench-hardening`](../plans/2026-12-06-performance-auto-storage-and-bench-hardening/plan.md),
step S3.1). Those rows are **Open** and do not change, supersede, or renumber
R1–R60; R61 qualifies R44's cache-privacy rule by reuse, and R62 qualifies
R28's first-emission rule for the handoff case only.

## 4. Interfaces

### 4.1 Types (in `seeky-core`, re-exported by `seeky-engine`)

The following PoC types move unchanged (field names, serde names, and order):
`Root`, `Counts`, `DocumentView`, `SearchHit`, `IndexProgress`,
`IndexSummary`, `IndexHealth`, `Backend`, `EngineInfo`, `SearchResponse`. The
PoC `Status` is renamed `EngineStatus` and keeps its JSON shape.

```rust
pub type RootId = String;   // PoC root ID (unchanged format)
pub type DocId = String;    // PoC document ID (unchanged format)

pub struct SearchRequest {
    pub query: String,
    pub limit: Option<usize>, // PoC default 20, clamped to 1..=50
}
```

`EngineStatus` keeps the PoC `Status` fields, including `model_root`,
`npu_model`, `pdfium`, and `db_path` as display strings (redaction of these is
SPEC-0014's job, not v1's).

### 4.2 `Engine` (in `seeky-engine`)

```rust
#[derive(Clone)]
pub struct Engine { /* Arc<Inner> */ }

pub struct EngineConfig {
    pub data_dir: PathBuf,             // app-data directory; seeky.db lives here
    pub resource_dir: Option<PathBuf>, // bundled resources (PoC NPU IR)
}

pub trait EngineEvents: Send + Sync + 'static {
    fn index_progress(&self, progress: &IndexProgress);
    fn index_health(&self, health: &IndexHealth);
}

impl Engine {
    pub fn open(config: EngineConfig, events: Arc<dyn EngineEvents>) -> Result<Engine, EngineError>;

    pub fn status(&self) -> Result<EngineStatus, EngineError>;

    pub fn add_root(&self, path: &Path) -> Result<Root, EngineError>;
    pub fn remove_root(&self, id: &RootId) -> Result<(), EngineError>;
    pub fn list_roots(&self) -> Result<Vec<Root>, EngineError>;
    pub fn set_root_watching(&self, id: &RootId, enabled: bool) -> Result<Root, EngineError>;

    pub fn set_backend(&self, backend: Backend) -> Result<EngineStatus, EngineError>;
    pub fn probe_backend(&self, backend: Backend) -> Result<EngineInfo, EngineError>;

    /// PoC `start_index`: add (or reuse) the root at `path`, start watching it
    /// if enabled, then index it. Blocking; call from a worker thread.
    pub fn index_path(&self, path: &Path) -> Result<IndexSummary, EngineError>;
    pub fn cancel_indexing(&self);

    /// Blocking; single stage (v2 adds progressive stages).
    pub fn search(&self, request: &SearchRequest) -> Result<SearchResponse, EngineError>;
    pub fn document(&self, id: &DocId) -> Result<Option<DocumentView>, EngineError>;
    /// Path of an indexed document, for the shell's open/reveal action only.
    pub fn document_path(&self, id: &DocId) -> Result<Option<PathBuf>, EngineError>;

    pub fn shutdown(self) -> Result<(), EngineError>;

    // SPEC-0006-R82, v0.29: for a start that failed on damage. Both take the `EngineConfig`,
    // need no open `Engine`, and hold the instance lock (SPEC-0007-R13). Step S2.5 adds the
    // signatures here.
    //   Engine::damaged_index(&config)              the folders that a rebuild can keep, or none
    //   Engine::rebuild_damaged_index(&config, ..)  the rebuild, with typed errors
}
```

### 4.3 Errors

```rust
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("not found: {0}")]            NotFound(String),
    #[error("invalid input: {0}")]        InvalidInput(String),
    #[error("model unavailable: {0}")]    ModelUnavailable(String),
    #[error("storage error: {0}")]        Storage(#[from] seeky_store::Error),
    #[error("inference error: {0}")]      Inference(#[from] seeky_infer::Error),
    #[error("extraction error: {0}")]     Extraction(#[from] seeky_extract::Error),
    #[error("watcher error: {0}")]        Watcher(String),
    #[error("io error: {0}")]             Io(#[from] std::io::Error),
    #[error("internal error: {0}")]       Internal(String), // poisoned lock, joined thread panic
    #[error("network folder refused")]    NetworkRoot, // ADR-0052; carries no path
}
```

`NetworkRoot` (v0.12, ADR-0052) is returned only by `add_root` and
`index_path`, for a path whose first component is a UNC, verbatim-UNC, device,
or non-disk verbatim prefix (checked before canonicalization), or whose
canonical form is one. `MetadataUnavailable` and `SearchBusy` are listed in
§9.4.8 and §10.4.2.

Each library crate defines its own `Error` and `type Result<T> = std::result::Result<T, Error>`.
Error message texts may differ from the PoC; error conditions may not.

### 4.4 Shell commands (`seeky-desktop`)

| Command | Engine call | Change from PoC |
|---|---|---|
| `get_status` | `status` | none |
| `add_root(path)` | `add_root` | none (the path comes from the native folder dialog) |
| `remove_root(id)` | `remove_root` | none |
| `list_roots` | `list_roots` | none |
| `set_root_watching(id, enabled)` | `set_root_watching` | none |
| `set_backend(backend)` | `set_backend` | none |
| `probe_backend(backend)` | `probe_backend` | none |
| `start_index(path)` | `index_path` (in `spawn_blocking`) | none |
| `cancel_index` | `cancel_indexing` | none |
| `search_documents(query, limit)` | `search` (in `spawn_blocking`) | none |
| `get_document(id)` | `document` | none |
| `open_document(id)` | `document_path`, then open or reveal (§5.4) | replaces `open_local_file(path)` |

Each command body is a call plus error mapping; no other logic. v2 adds exactly
one declared exception (§10.4.5): `start_search` also runs the forwarding loop
that moves engine-produced updates and the one terminal failure message onto a
Tauri channel, and it contains no
search, ranking, filter, or snippet logic.

## 5. Behavior details

### 5.1 Ownership

The engine owns the database connection, the inference engine, the watcher
manager, health state, the index lock, and the cancellation flag (the PoC
`AppState` minus Tauri). The shell stores one `Engine` in Tauri state and an
`EngineEvents` implementation that holds the `AppHandle` and calls `emit`.

### 5.2 Concurrency (unchanged from the PoC)

v1 keeps the PoC model on purpose: one mutex around the SQLite connection, one
around the inference engine, an index lock, and an atomic cancellation flag.
This keeps audit deviation A7 (search can wait for indexing) visible and
measurable until WP-2.1, WP-2.4, and WP-3.1 replace it. No new lock may be held
across inference or user-file I/O.

### 5.3 Tracing spans

`index.path`, `index.scan`, `index.file`, `index.extract`, `index.chunk`,
`index.embed`, `index.store`, `watch.batch`, `search`, `search.lexical`,
`search.filename`, `search.dense`, `search.fuse`, `search.hydrate`,
`search.snippets`. Fields are
counts, sizes, durations, IDs, and extension; never content or full paths. No
subscriber is installed by the engine; the shell installs none in v1, so
runtime behavior is unchanged.

### 5.4 Opening documents (audit A8)

1. The webview sends a document ID.
2. The engine returns the indexed path, or `None`.
3. If the extension (lowercased) is in the open allowlist, the shell opens the
   file with the OS default handler; otherwise it reveals the file in the
   system file manager. Open allowlist (document types only):
   `txt md markdown rst log pdf docx xlsx xls pptx csv json jsonl xml yaml yml toml html htm`.
   Source code of any language (`c cpp h hpp for f90 py js ts rs go java cs sh
   ps1 sql …`, the source-code class of
   [ADR-0024](../adr/0024-source-code-indexing-opt-in.md)) is never opened
   directly, because some default handlers execute it (for example `.js` with
   Windows Script Host, `.py` with the Python launcher); neither is any type
   outside the allowlist.
4. If the file no longer exists, the shell returns an error.

### 5.5 Golden test

- **Corpus:** `apps/desktop/demo/` (five files, committed), indexed into a fresh
  temporary data directory.
- **Queries:** at least 10, committed with the snapshot: single and multi-term
  English, Portuguese, a filename-only match, a query with FTS5 special
  characters, an accented Portuguese term, and a no-hit query.
- **Runs:** `golden_lexical` with no model (the semantic channel is disabled)
  and PDFium pointed at a nonexistent path, so the PDF is skipped on every
  machine; `golden_hybrid_cpu` (`hw-tests`) with the model that the application
  installs (ADR-0043, the pack that `SEEKY_MODEL_DIR` names) on the CPU backend and
  the local PDFium.
- **Comparison:** per query, the ordered list of (relative path, chunk start,
  chunk end, page, matched channels) must be identical, and scores within the
  tolerance of R3. Items whose scores tie within the tolerance may swap order.
- **Snapshot:** JSON under `crates/seeky-engine/tests/golden/`, with a header
  recording the PoC commit, backend, and Seeky version, and in the hybrid file the
  model. Re-capturing it later requires a reason in the commit message and a CHANGELOG
  entry.
- **The order of the application (amendment 2026-12-25, v0.20,
  [ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md)).** From
  baseline 3 on, both files hold what a user of the application sees: the pipeline of
  R69 with the default `RankingConfig`. They have one number, the version of the
  pipeline (`PIPELINE_VERSION`, exported by `seeky-engine`), which every record of a
  measurement names (SPEC-0003-R43). An accepted ADR or spec that changes this order
  raises the number and re-captures them under the rules of the next item, and the same
  commit updates the table of decisions that rest on measurements
  ([`decisions.md`](../benchmarks/decisions.md)). The corpus has five files, so a change
  that these questions do not show raises the number too.
- **Snapshot baseline and authorized re-capture (amendment 2026-11-29, v1.2).**
  A snapshot is a *versioned baseline*: the header records a
  `golden_baseline_version` in addition to the fields above. An Accepted spec
  that authorizes a change to extraction, chunking, tokenization, or the
  embedding input recipe may re-capture the snapshot **in the same commit as the
  behavior change**, provided the commit (a) carries the old and the new snapshot
  files in the diff, (b) names the authorizing spec and requirement IDs in the
  message, and (c) adds a CHANGELOG entry. This is not a tolerance change and not
  a way to hide a regression: the comparison rule above still applies unchanged
  between two runs of one baseline, and the new baseline must be justified by the
  authorizing spec, never by a failing test. The `sdc-smoke` gate
  ([SPEC-0003](SPEC-0003-evaluation-harness.md) R31, `--allow-config-change`) is a
  separate mechanism and is **not** a substitute for this clause. This clause
  reads [SPEC-0006](SPEC-0006-storage-index-backends-and-generations.md) R23's
  "committed snapshot unchanged" as "unchanged within a baseline", as decided in
  the decision log (D-0015); it is the mechanism SPEC-0008 Q13 uses for its
  extraction/chunking change.

## 6. Acceptance

### 6.1 Tests (written before the move)

| Test | Requirement IDs |
|---|---|
| PoC capture test → committed snapshot | R4 |
| `golden_lexical`, `golden_hybrid_cpu` | R3, R15 |
| `a_capture_of_another_order_needs_a_new_version` | R4 |
| `every_entry_point_returns_the_list_of_the_session`, `a_typed_filter_is_not_embedded_on_any_entry_point`, `a_blocking_search_is_a_use_of_the_reranker`, `stage_panic_terminates_without_poisoning_the_engine` | R69 |
| `the_first_results_do_not_depend_on_the_requested_quantity` | R17 |
| `engine_is_send_sync_clone` (static assertion) | R2 |
| `open_allowlist_reveals_code_and_unknown_types` | R7 |
| `document_path_unknown_id_is_none` | R6 |
| `events_sink_receives_progress_and_health` | R9 |
| `cancel_returns_cancelled_summary` | R10 |
| `index_path_calls_are_serialized` | R11 |
| `spans_carry_no_content_or_paths` | R13 |
| `shutdown_stops_watchers` | R14 |
| `config_resolves_explicit_locations` | R16 |
| The 9 PoC tests in their new crates | R15 |
| `derived_sets_name_their_rules_and_state`, `an_index_with_an_old_derived_set_becomes_current` | R70 |
| `a_hit_for_a_file_names_why_it_has_no_text`, `a_hit_for_a_passage_serializes_as_before`, `every_recorded_outcome_has_one_reason` | R71 |
| `the_offset_of_the_request_reaches_the_analyzer_on_every_entry_point`, `an_offset_beyond_a_day_is_invalid` | R72 |
| `a_hit_names_its_copies`, `a_hit_without_copies_serializes_as_before` | R73 |
| `a_session_says_which_index_did_not_answer` | R74 |
| `an_update_names_the_typed_filters`, `a_typed_filter_has_the_bytes_of_its_piece`, `words_that_stay_text_name_no_filter` | R77 |
| `an_update_says_when_meaning_covers_only_part`, `an_update_says_when_meaning_is_not_ready`, `a_failed_query_vector_is_said` | R78 |
| `an_update_says_which_words_a_hit_has`, `a_hit_by_name_shows_a_passage_with_a_word`, `no_word_needs_both_indexes_to_answer` | R79 |
| `every_emission_carries_its_snippets`, `an_identifier_query_has_snippets_in_its_last_list`, `the_first_lists_ask_no_snippet_model` | R80 |
| `the_html_preview_anchors_the_passage`, `a_passage_that_is_not_found_leaves_the_first_mark`, `the_passage_is_found_by_the_shared_examples` | R81 |
| `the_dense_stage_starts_before_the_quick_list_is_sent`, `the_quick_list_does_not_wait_for_the_model`, `a_pass_that_ends_at_instant_embeds_nothing`, `an_early_embedding_changes_no_list` | R82 |
| `replaced_searches_do_not_make_the_engine_busy`, `live_workers_never_exceed_thirty_two`, `a_superseded_search_starts_no_model_call` | R83 |

### 6.2 Benchmark gates

None. Phase 0 has no performance gate; the golden test guards ranking
behavior. Index and search timings must not be claimed better or worse.

### 6.3 Inspection

- `apps/desktop/src-tauri` contains only commands, the event sink, path
  resolution from Tauri, and `run()` (R1, R8).
- Every shell command is a single engine call plus error mapping (§4.4).
- The React UI changed only the `open_document` call (R5).
- `cargo tree` confirms the shell's dependencies (R8) and no `anyhow` in
  libraries (R12).

## 7. Risks and open questions

| # | Item | Decides | When | Blocking |
|---|---|---|---|---|
| 1 | ~~Open allowlist in §5.4~~ **Resolved 2026-11-27:** source files of any language are never opened directly, and code indexing becomes opt-in ([ADR-0024](../adr/0024-source-code-indexing-opt-in.md)) | Maintainer | Done | No |
| 2 | Hybrid golden determinism: ONNX Runtime CPU results can vary slightly with thread count; if the 1e-6 tolerance flakes, fix intra-op threads in the test rather than loosening the tolerance | Implementer | WP-0.2 | No |
| 3 | Error texts shown in the UI may change with `thiserror` (§4.3); acceptable for a PoC, noted in CHANGELOG | Maintainer | WP-0.2 | No |
| 4 | The audited `unsafe` PATH mutation (SPEC-0001 §5.3, A9) moves into `seeky-infer` unchanged until WP-2.1 | Implementer | WP-0.2 | No |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.29 | 2026-12-27 | R57: a rebuild of a damaged index (SPEC-0006-R82) copies no history and deletes the damaged file; from step S2.4 on there is no quarantine. §11.2 and §11.7 Q2 follow. §4.2 adds the two functions of `Engine` that need no open engine (plan `2026-12-26-rebuild-damaged-index`, step S1.1, [ADR-0122](../adr/0122-a-damaged-index-is-rebuilt-on-request.md)). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.28 | 2026-12-26 | **Two stages leave ([ADR-0118](../adr/0118-two-options-that-gain-nothing-leave.md), plan `2026-12-25-search-ranking`, step S8.5).** `SearchStage` has no `Length` and no `Diversify` (R30, §10.4.4, §10.5.2). `Refined` reports `snippets` only, `Reranked` reports `rerank` and `reaggregate`. A reader of the telemetry that knows the two names sees them no more; reports from before stay readable. |
| 0.27 | 2026-12-26 | **Speed of a search (plan `2026-12-25-search-ranking`, step S6.1, [ADR-0112](../adr/0112-equal-passages-take-one-place.md)).** Adds R82 (names, full text, and the embedding start together; the quick list waits for no model) and R83 (a replaced search stops; it makes no search busy). Amends R17, R31, R32, R34, §9.5.1, §10.5.2 to §10.5.4, and §10.6.2: what they say today holds until the step that each names. |
| 0.26 | 2026-12-26 | R18 and §5.3: files with a code first, then the score, then R89 of SPEC-0010; no hash and no database identifier decides. R79: `words` and `why` are always there, because the switch of the score left (step S4.11) |
| 0.25 | 2026-12-26 | **One relevance score ([ADR-0110](../adr/0110-one-relevance-score.md), plan `2026-12-25-search-ranking`, step S4.1).** Amends R18 and §9.5.2: from step S4.7 on, hits of equal score are ordered by the newer file and the better path, never by an ID; from step S4.10 on, a file without text has no fixed place among reranked documents. |
| 0.24 | 2026-12-26 | **The screen says what happened ([ADR-0111](../adr/0111-the-screen-says-what-happened.md), plan `2026-12-25-search-ranking`, step S5.1).** Adds R77 (the typed filters of an update), R78 (the state of the search by meaning), R79 (which words each hit has, and the passage of a hit by name), R80 (snippets in every emission), and R81 (the anchor of the passage in the HTML preview). Amends R30, R39, R67, and §10.4.1. |
| 0.23 | 2026-12-26 | **The words of a query are read once ([ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md), plan `2026-12-25-search-ranking`, step S3.1).** Adds R75 (`typing`: the person is still writing the last word) and R76 (`marks`: the words to mark, for the snippet and every preview), both optional for a caller (R76 holds since step S3.9, R75 since S3.8). R66 and R67 take these marks in place of eight spellings (since step S3.10). |
| 0.22 | 2026-12-26 | **Every file can be found ([ADR-0106](../adr/0106-every-file-can-be-found.md), plan `2026-12-25-search-ranking`, step S2.1).** Adds R71 (a hit can be a file without text, and says why it has none), R72 (the offset of the caller from UTC), R73 (the copies of a hit), and R74 (which index did not answer), all `Open` until their steps. Amends R25, R41, §9.4.1, and §10.5.9: these optional fields are the only change of the v1 shapes. Amends R61 (the offset is part of the key) and R70 (the identities of the files are a derived set). R18 says that the score before rounding decides the order. §10.5.10 says which recorded outcome gives which reason |
| 0.21 | 2026-12-26 | §9.5.1 said that the evaluation mode reads more candidates than the application. It does not since 0.20: the depths come from the ranking configuration in both modes (R17), and the requested number only cuts the list (plan `2026-12-25-search-ranking`) |
| 0.20 | 2026-12-25 | **One search ([ADR-0105](../adr/0105-a-measurement-names-what-it-measured-and-expires.md), plan `2026-12-25-search-ranking`, step S1.1).** Adds R69 (every entry point runs the pipeline of the application) and R70 (derived sets are named, and a caller can wait for them). Amends R3, R4, R25, R41, and §5.5: the golden files hold the order of the application, captured again once, under one number, the version of the pipeline. Amends R17: the requested quantity only cuts the list, and never reads deeper. §10.3 and §10.4 follow: `search` and `search_with` run the same pipeline as a session. |
| 0.19 | 2026-12-23 | **One deadline for the exit ([ADR-0099](../adr/0099-an-exit-has-a-limit.md), plan `2026-12-23-bounded-fts-merge`, step S0.1).** Amends R14 and R48: the join of the watcher and of the workers shares the deadline of SPEC-0007-R67 instead of having no limit. Amends R55: when the writer did not end within its limit, the rebuild of the history table is owed to the next shutdown. |
| 0.18 | 2026-12-08 | **API v2.5 structured Office and OpenDocument preview (§13, R64 amendment, R68)**, [ADR-0089](../adr/0089-structured-office-and-odf-preview.md), plan `2026-12-08-structured-office-and-odf-preview`. Extends `PreviewKind` with `Document` (`docx`, `odt`), `Spreadsheet` (`xlsx`, `xls`, `ods`), and `Presentation` (`pptx`, `odp`), and adds redacted `PreviewOffice` DTOs plus `Engine::preview_office(doc_id, sheet_hint, row_hint, slide_hint)` with zero new Rust crates, zip-bomb decompression guards, strict per-format caps, raster-only bounded embedded images (never SVG), and zero path or content logging. R68 starts `Planned`. |
| 0.17 | 2026-12-08 | **Amends R67 (bounded local sibling CSS/raster inlining, low-specificity typographic fallback, and `PreviewHtml.external_resources_blocked`)**, plan `2026-12-08-html-preview-local-assets-and-notice`. Extends HTML preview sanitization to inline bounded local `<link rel="stylesheet">` (≤ 128 KiB/file, ≤ 256 KiB total, sanitized) and local raster `<img>` assets (≤ 512 KiB/image, ≤ 1 MiB total, never SVG) strictly within the HTML file's canonicalized parent directory, injects a low-specificity `:where(html, body)` system typographic fallback, and reports `external_resources_blocked: bool` when scripts or remote visual assets are stripped (excluding plain `<a href>` hyperlinks). |
| 0.16 | 2026-12-08 | **API v2.4 Markdown and HTML bounded source preview and HTML sanitization + highlight injection (§13, R64 amendment, R67)**, [ADR-0088](../adr/0088-markdown-and-html-preview.md), plan `2026-12-08-markdown-and-html-preview`. Extends `PreviewKind` with `Markdown` (`md`, `markdown`) and `Html` (`html`, `htm`) and adds `PreviewSource`, `PreviewHtml`, `Engine::preview_markdown_source(doc_id, max_bytes)`, and `Engine::preview_html(doc_id, terms, max_bytes)` with a 256 KiB default / 512 KiB hard cap, encoding-aware decoding, streaming zero-dependency HTML sanitization + folded text-node highlight injection, strict inner meta-CSP, and zero path/term/content logging. R67 starts `Planned`. |
| 0.15 | 2026-12-08 | **API v2.3 preview rendering, neighbor-passage text context, and PDF highlight boxes (§13, R63–R66)**, [ADR-0084](../adr/0084-preview-rendering-boundary.md), plan `2026-12-06-preview-rendering-and-highlights`. Adds additive `Engine::preview_text_context` (`TextContextWindow`), `Engine::preview_info` (`PreviewKind`, `PreviewInfo`), `Engine::preview_page` (`PreviewPage`), and `Engine::preview_page_highlights` (`NormalizedRect`, `PreviewPageHighlights`). R63–R66 start `Planned`; v1/v2 search, storage schema, and existing `get_document` are unchanged. |
| 0.14 | 2026-12-07 | **Accepted (maintainer directive, 2026-12-07), plan `2026-12-07-search-history-dedup`, [ADR-0080](../adr/0080-search-history-deduplication.md).** Amends SPEC-0002-R53, §11.5, and §11.6.1 for full deduplication of `search_history` by exact `(query, canonical filters_json)`: repeating a search inserts a new row with the current timestamp and securely deletes (R55) prior matching row(s) in the same transaction; `Engine::open` retention deduplicates legacy duplicate rows (keeping the newest per pair) before age and cap eviction. No schema migration or signature change. |
| 0.13 | 2026-12-06 | **API v2.2 single-slot `Refined` handoff (§12, R61–R62)**, plan `2026-12-06-performance-auto-storage-and-bench-hardening` step S1.2 and Wave 3. One bounded, digest-keyed, generation- and store-change-verified record of a delivered `Refined` emission, holding no lease, transaction, worker slot, or plaintext query (R44), so a Tier-2 `start_search` for the same normalised request runs only the `Reranked` stages and emits a single `Reranked` update (R62), which cannot regress a view already at `Refined` and keeps R37's progressive-equals-blocking equality. Both rows are `Open`. §10.6.1 gains the pairing test. |
| 0.12 | 2026-12-01 | Records only: section 6.1 now names the test that exists for R16 (`config_resolves_explicit_locations`, `inline_filter_is_applied_before_the_first_ranking_stage`, `dense_calibration_precedes_the_ranking`, `highlight_ranges_are_valid_into_the_hit_snippet`, `pending_jobs_replay_after_a_restart`), as `tools/spec-tests` reports them; no requirement text changed. |
| 0.12 | 2026-11-30 | §4.3 lists `EngineError::NetworkRoot` (maintainer decision D-0147, [ADR-0052](../adr/0052-network-roots-are-refused.md)): `add_root` and `index_path` refuse UNC and device roots before canonicalizing; the shell maps it to a stable code the UI localizes. Additive variant; no requirement ID changes. |
| 0.11 | 2026-11-30 | **Accepted §11 (delegated: llm:grok@2026-11-30, 2026-11-30, ADR-0029).** No requirement text changed at acceptance. R50–R60 stay Open for WP-7.10. |
| 0.11 | 2026-11-30 | Review correction (PR #138, still Draft): a `search.history.enabled` value other than absent, `1`, and `0` makes `record_search` return `Ok(None)` and write nothing, does not change the key, and does not take the R56 wipe. Open still age- and cap-evicts that value with the R55 mechanism (R54). `search_history_enabled()` returns `false`, so the Settings switch shows off. §11.5.2 and §11.7 Q5 match. `unknown_enabled_value_does_not_record_or_delete` keeps an in-policy row and removes an over-age row. R1–R49 are unchanged. Not Accepted. |
| 0.11 | 2026-11-30 | Review correction (PR #138, still Draft): every history deletion uses the R55 mechanism, including age and cap eviction (R54) and the open-path wipe when `search.history.enabled` is `0` (R56). Byte-scan tests cover those paths. §11.5.2 and §11.7 Q3 match. R1–R49 are unchanged. Not Accepted. |
| 0.11 | 2026-11-30 | **Draft search-history addendum (§11, R50–R60, WP-7.10, [ADR-0045](../adr/0045-local-search-history.md)).** Adds the metadata-database `search_history` table (additive migration only, independent of generations), `record` / `list` / `delete` / `clear`, the on-by-default setting, retention of 180 days and 1,000 entries on every write and at startup, real deletion, privacy redaction, and six narrow shell commands. R1–R49 are unchanged. R36 is clarified, not rewritten: sessions still do not persist queries. Not Accepted. |
| 0.10 | 2026-11-30 | API v2.1: `start_search`'s channel carries `SessionMessage` (`Update` or one typed `Failed`), defined in `seeky-engine` with a category-only payload and untagged serialization so an update's wire bytes are unchanged; §10.4.1/§10.4.5. R35 stays Open (its named failure test is not yet the shipped one); R46's verification list gains the shell terminal test. |
| 0.1 | 2026-11-27 | Initial draft of API v1 |
| 0.2 | 2026-11-27 | Accepted; open allowlist decided: source files are never opened directly (ADR-0024) |
| 0.2 | 2026-11-27 | WP-0.2 implemented R2-R4, the engine halves of R1/R6, and R9-R16; R5, R7, R8, and the shell halves of R1/R6 remain for WP-0.3 |
| 0.2 | 2026-11-27 | WP-0.3 implemented R1 and R5-R8: the shell calls only Engine, accepts document IDs instead of paths, opens only the §5.4 allowlist, and reveals source/unknown types. All v1 requirements are implemented |
| 0.3 | 2026-11-27 | Draft v1.1 evaluation extension (R17–R25): depth to 1,000 with deterministic ordering, in-process stage telemetry, an uncached query-embedding probe, exact extension/date/folder/size filters with push-down/post reporting and typed unavailable-metadata errors, and a canonical configuration snapshot for hashing. Not accepted; no v1 requirement changed |
| 0.4 | 2026-11-27 | Maintainer accepted the v1.1 evaluation extension with the §9.7 proposals as written; R17–R25 move from Draft to Open. Unblocks WP-1.2 and WP-1.6; no v1 requirement changed |
| 0.6 | 2026-11-29 | §5.5 amendment (v1.2, decision log D-0015): a snapshot is a versioned baseline (`golden_baseline_version` in the header), and an Accepted spec that authorizes an extraction/chunking/tokenizer/input-recipe change may re-capture it in the same commit with both snapshots in the diff, the authorizing spec's IDs, and a CHANGELOG entry. This reads SPEC-0006-R23's "committed snapshot unchanged" as "unchanged within a baseline" and is the mechanism SPEC-0008 Q13 uses; the `sdc-smoke` `--allow-config-change` path remains separate. No requirement ID changes |
| 0.5 | 2026-11-27 | WP-1.2 implemented R17–R25: evaluation depth, deterministic order, telemetry, uncached query-embedding probe, structured filters with pushdown/post reporting, and the config snapshot. v1 search and payloads are unchanged |
| 0.7 | 2026-11-29 | **Draft API v2 progressive search (§10, R26–R49, WP-4.3).** Adds `SearchSession` start/next/cancel with the Instant/Hybrid/Refined/Reranked emissions of SPEC-0010 §5.1, per-stage budgets S1–S4/S6, supersession, bounded delivery, fail-open and typed terminal outcomes, capabilities on every update, the structured snippet payload SPEC-0011-R31 asks for, interactive filters, a process-local query-embedding LRU, ranking-config plumbing, `IndexControl` publication (SPEC-0007 §4.5), and `EngineConfigSnapshot` schema 2 with the authoritative `RankingConfig`. No v1/v1.1 search-result, command, or golden change; the versioned diagnostics/snapshot bumps and the additive error variant are declared in v0.8 |
| 0.8 | 2026-11-29 | Second-review correction (PR #93, still Draft): `Document` repeats in `Instant` and `Hybrid` as SPEC-0010 §5.1 says, so R30/§10.5.2 now name `Retrieve`, `Document`, and `Diversify` and the repeat tests cover all three; the declared v1.1 changes are explicit — `SearchTelemetry` schema 2 with the extended stage/delivery sets, `EngineConfigSnapshot` schema 2, `EngineError::SearchBusy`, the narrow R25 amendment, and the single §4.4 `start_search` transport exception — with the missing v1.1 telemetry/snapshot/error tests (R41, §10.5.9, Q11); R28/§10.5.1 say one terminal outcome exposed as `Finished` on every later poll; R48/§10.5.8 define SPEC-0007's 2,000 ms shutdown budget, the micro-batch retirement bound, and `SessionError::ShutdownTimeout` against v1 R14 |
| 0.9 | 2026-11-29 | **Accepted API v2 (delegated, ADR-0029).** No requirement text changed at acceptance; the v2 rows remain `Open` for WP-4.3. |

## 9. API v1.1 evaluation extension (Implemented)

> **Status: Accepted 2026-11-27 and implemented by WP-1.2.** This section is
> the behavior-preserving extension requested by SPEC-0003 H1 questions 1–3. It
> adds evaluation-only capability. §1–§8 remain the accepted v1 contract and are
> not changed. The §9.7 proposals are accepted as written.

### 9.1 Problem and goal

`seeky-bench` (SPEC-0003 WP-1.2, WP-1.6, B0) needs engine capabilities that API
v1 does not expose:

1. Recall@100 (methodology Q3) needs more than the 50-hit v1 cap.
2. `perf` needs stage and query-embedding timings from the headless engine
   rather than from logs, which would violate the API boundary (ADR-0015).
3. Mixed semantic/metadata queries (SPEC-0004 R15) carry extension, date,
   folder, and size predicates; post-filtering a truncated list can starve the
   ranking and cannot establish Q2 for that category.
4. SPEC-0003 R16 needs a privacy-safe, stable semantic configuration snapshot
   to hash.

`seeky-eval` already computes arbitrary cutoffs, but `seeky-bench` must fail
closed with `INSUFFICIENT_DEPTH` when the engine cannot supply enough depth.
This extension removes that blocker without changing product search, progressive
search, or any v1 payload.

Done means: a lexical or hybrid evaluation can request up to 1,000 ranked hits,
receive a deterministic order, measure per-stage and batch-1 query-embedding
latency, apply the four filter classes exactly and see whether they were pushed
down or applied after retrieval, and hash the effective engine configuration —
all through `Engine`, with no Tauri, logging, or path leakage.

### 9.2 Scope

- **In:** evaluation search mode with depth 1–1,000 and candidate-depth
  reporting; a deterministic total order; opt-in in-process stage timing;
  an uncached batch-1 query-embedding probe; exact structured metadata filters
  with push-down/post reporting and typed unavailable-metadata errors; a
  canonical, privacy-safe configuration snapshot and its SHA-256.
- **Out:** progressive Instant/Hybrid/Refined delivery, `subscribe`, and
  cancellable multi-stage search (API v2, WP-4.3); product filter syntax
  (`ext:`, `in:`, date expressions), UI, and shell commands; document-layer
  aggregation, deduplication, reranking, or diversity changes (later phases);
  scoring, chunking, embedding, and model changes; index migration or metadata
  backfill (absent metadata fails closed); new dependencies; any new budget,
  quality claim, or inference engine.

### 9.3 Requirements (EARS)

Accepted 2026-11-27: each row is `Open` until implemented; no v1 row changes.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0002-R17 | When `Engine::search_with` runs with `SearchMode::Evaluation` and `SearchRequest.limit = n`, the engine shall accept `1 <= n <= 1000`, ask each first-stage retriever for the depth of the `RankingConfig` that the engine holds, whatever `n` is, so that `n` only cuts the list, return at most `n` unique chunk hits, and report the effective candidate depths, the returned hit and distinct-document counts, and whether any candidate cap was reached; `n = 0` or `n > 1000` shall fail with `InvalidInput`, and `SearchMode::Interactive` shall keep the v1 clamp to `1..=50`. From step S6.5 of plan `2026-12-25-search-ranking` on (ADR-0112), a depth of the full text and of the vectors counts places, and each of these two retrievers is asked for twice as many passages (SPEC-0010-R94). | `eval_depth_accepts_1000_and_rejects_1001`; `the_first_results_do_not_depend_on_the_requested_quantity`; `depth_report_counts_distinct_documents_and_cap`; `interactive_search_keeps_v1_depth_clamp`; from S6.5: `equal_passages_take_one_candidate_slot` (SPEC-0010-R94) | Implemented (WP-1.2) |
| SPEC-0002-R18 | The engine shall order search hits by the number of the codes of the query that the file has, most first (SPEC-0010-R88), then by the score as computed, before it is rounded to three decimals for the response, descending. Hits of equal score are ordered as SPEC-0010-R89 says (the newer file, the better path, the full path, then the place of the passage in its file), so that for a fixed index, configuration, query, mode, and filter the serialized hit list is identical on every call; no hash and no database identifier decides. A file without text has its own score among reranked documents (SPEC-0010-R91). | `repeated_search_is_byte_identical`; property `candidate_insertion_order_does_not_change_ranking`; `ties_prefer_the_newer_file` (SPEC-0010-R89) | Implemented (WP-1.2; ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R19 | When `SearchOptions.telemetry` is true, the engine shall return a `SearchTelemetry` value with the schema version, `delivery_stage = single`, total duration, one timing record per executed search stage in canonical order, the query-embedding timing when the semantic channel runs, and the requested and returned hit counts; enabling telemetry shall not change any hit, score, order, filter outcome, or error, and no record shall contain query text or a query hash, document ID, title, path, snippet, absolute path, or user data. | `telemetry_records_each_executed_stage_once`; `telemetry_does_not_change_hits_or_filter_outcome`; `telemetry_omits_query_document_and_path_fields`; `search_with_emits_telemetry_schema_2` | Implemented (WP-1.2) |
| SPEC-0002-R20 | When `Engine::probe_query_embedding` is called, the engine shall perform exactly one batch-1 query embedding with cache bypass and return its duration and public model identity, or `Unavailable` when no semantic model is available; it shall not return the vector or text, shall not read or write the query-embedding cache, and shall not change the hits of a later search. | `query_embedding_probe_is_batch_one_and_uncached`; `query_embedding_probe_reports_unavailable_without_model`; `query_embedding_probe_does_not_change_search_results` | Implemented (WP-1.2) |
| SPEC-0002-R21 | When `SearchOptions.filters` is present in evaluation mode, the engine shall evaluate every predicate against indexed document metadata — extension equal to one of the listed lowercase extensions, `modified_after_ns` inclusive, `modified_before_ns` exclusive, `folder` as a complete-segment bytewise prefix of the path relative to the named root, and `min_bytes`/`max_bytes` inclusive — return only hits whose document satisfies all active predicates, and never ignore a predicate; filters combined with `SearchMode::Interactive` shall fail with `InvalidInput`. | `extension_filter_matches_case_insensitively_and_exactly`; `modified_filter_uses_inclusive_after_and_exclusive_before`; `folder_filter_matches_complete_root_relative_segments`; `size_filter_uses_inclusive_bounds`; `combined_filters_are_conjunctive`; `interactive_filters_are_rejected` | Implemented (WP-1.2) |
| SPEC-0002-R22 | The engine shall report every active predicate's application mode (`pushdown` or `post`), an aggregate mode that is `pushdown` only when all predicates were applied before candidate truncation, the examined and matched candidate counts, the returned count, and `possibly_incomplete`; post filtering shall examine the candidate pool before the final limit truncation and preserve the relative order of surviving hits; `possibly_incomplete` shall be exactly `DepthReport::candidate_cap_reached && FilterReport::matched < DepthReport::requested_hits`, so a bounded raw pool is never reported as a complete filtered ranking; a filter that matches nothing shall return an empty successful response rather than an error. | `filter_report_records_pushdown_and_post_per_predicate`; `post_filter_examines_pool_before_limit_truncation`; `post_filter_at_configured_depth_is_possibly_incomplete`; `filtered_search_at_exhausted_depth_is_complete`; `filtered_search_with_no_matches_is_empty_success` | Implemented (WP-1.2) |
| SPEC-0002-R23 | If an active predicate requires metadata that is absent, not representable, or not complete for the indexed documents, then the engine shall fail the request with `EngineError::MetadataUnavailable` naming only the metadata field and return no partial hits; a malformed filter (no predicate, invalid extension, non-normalized folder, `min_bytes > max_bytes`, or `modified_after_ns >= modified_before_ns`) shall fail with `InvalidInput`, and an unknown folder root shall fail with `NotFound`. | `missing_filter_metadata_is_metadata_unavailable`; `malformed_filter_is_invalid_input`; `unknown_filter_root_is_not_found`; `filter_error_names_field_not_path` | Implemented (WP-1.2) |
| SPEC-0002-R24 | `Engine::config_snapshot` shall expose the effective semantic configuration as canonical JSON and its lowercase SHA-256, identical for two engines with the same effective configuration regardless of data, resource, or output paths, changing when a semantic setting or an active model's content changes, excluding paths, credentials, timestamps, logging destinations, and user or host identity, and failing with `MetadataUnavailable` when an active model has no content hash. | `config_snapshot_is_canonical_and_stable`; `config_snapshot_is_path_independent`; `config_snapshot_changes_when_semantic_setting_changes`; `config_snapshot_requires_active_model_hash`; `config_snapshot_contains_no_paths_or_user_data` | Implemented (WP-1.2) |
| SPEC-0002-R25 | `Engine::search`, `SearchResponse`, `SearchHit`, `EngineStatus`, the §4.4 shell commands, and every v1 JSON payload shape shall keep their v1 signatures and fields (a `SearchHit` may carry the optional fields of R71 and R73, which are absent from every hit that they do not concern, and a request the optional offset of R72); `Engine::search` shall keep its v1 clamp, and its hits, scores, and order shall be those of R69; the v1.1 methods shall not be exposed as Tauri commands; and no v1.1 return value, error, or log record shall contain document content, titles, file names, absolute or user paths, query text, or secrets. | `v1_search_results_and_payload_are_unchanged`; existing `golden_lexical` and `golden_hybrid_cpu`; `v1_1_methods_are_not_shell_commands` (inspection); `new_outputs_contain_no_content_or_paths` | Implemented (WP-1.2) |

Dependency map for the requesting spec:

| SPEC-0003 | Engine capability |
|---|---|
| R15 | R17: evaluation depth and typed limit failures; the CLI remains harness-side |
| R16 | R24: semantic snapshot and hash |
| R17 | unchanged v1 index, root, and status API; the sidecar is `seeky-bench`'s |
| R18 | R17, R18, R21: depth, deterministic order, filters |
| R22 | R19, R24, R25: no content, paths, or identifiers in new outputs |
| R25 | R19, R20: stage timings and batch-1 query-embedding latency |
| R26 | R20 plus the unchanged search and status APIs; time-to-searchable and interference need no new surface |
| R31 | R18: repeat-run order determinism |
| R32 | R21–R23: exact filters, mode/truncation reporting, typed errors |

### 9.4 Interfaces

#### 9.4.1 Search types (in `seeky-core`, re-exported by `seeky-engine`)

`SearchRequest` (§4.1) stays exactly as it is. `SearchMode` and `SearchOptions`
are new and default to v1 behavior.

```rust
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SearchMode {
    #[default]
    Interactive, // v1 semantics, including the 1..=50 clamp
    Evaluation,  // v1.1 evaluation depth and filters
}

#[derive(Clone, Debug, Default)]
pub struct SearchOptions {
    pub mode: SearchMode,
    pub filters: Option<MetadataFilter>, // Some => mode must be Evaluation
    pub telemetry: bool,                 // false => no timing overhead
}

pub struct SearchOutcome {
    pub response: SearchResponse,        // §4.1, unchanged shape
    pub depth: DepthReport,
    pub filter: Option<FilterReport>,
    pub telemetry: Option<SearchTelemetry>,
}

pub struct CandidateDepths {
    pub filename: usize, // 0 when the retriever is disabled
    pub lexical: usize,
    pub dense: usize,
}

pub struct DepthReport {
    pub requested_hits: usize,
    pub returned_hits: usize,
    pub distinct_documents: usize,
    pub candidate_depths: CandidateDepths,
    /// True when a retriever returned exactly its requested depth or the
    /// ranked pool was truncated before the final response, so lower-ranked
    /// eligible hits may exist.
    pub candidate_cap_reached: bool,
}
```

`SearchResponse` and `SearchHit` are not extended here: the shell's JSON payload
shape stays byte-compatible (R5, R25). Since v0.22 a hit may carry the optional
fields of R71 and R73.

#### 9.4.2 Engine methods

```rust
impl Engine {
    // v1 signature and behavior, unchanged.
    pub fn search(&self, request: &SearchRequest) -> Result<SearchResponse, EngineError>;

    /// Evaluation and perf entry point. Never a shell command.
    pub fn search_with(
        &self,
        request: &SearchRequest,
        options: &SearchOptions,
    ) -> Result<SearchOutcome, EngineError>;

    /// One uncached batch-1 query embedding; no vector is returned.
    pub fn probe_query_embedding(
        &self,
        text: &str,
    ) -> Result<QueryEmbeddingProbe, EngineError>;

    /// Canonical semantic configuration for hashing (SPEC-0003 R16).
    pub fn config_snapshot(&self) -> Result<EngineConfigSnapshot, EngineError>;
}
```

`search(request)` shall be exactly `search_with(request, &SearchOptions::default()).response`
in behavior, including the v1 clamp and JSON shape. Sharing one pipeline is
required; a second ranking implementation is not. The inherently variable
`took_ms` field is not part of an equality test; hits, scores, order, and
errors are.

#### 9.4.3 Metadata filters

```rust
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MetadataFilter {
    /// Exact extensions, ORed, lowercase without a leading dot.
    /// Empty means no extension constraint.
    pub extensions: Vec<String>,
    /// Inclusive lower bound on the indexed modified time, UTC ns.
    pub modified_after_ns: Option<i64>,
    /// Exclusive upper bound on the indexed modified time, UTC ns.
    pub modified_before_ns: Option<i64>,
    /// Root-scoped, corpus-relative folder prefix.
    pub folder: Option<FolderFilter>,
    /// Inclusive size bounds in bytes.
    pub min_bytes: Option<u64>,
    pub max_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderFilter {
    pub root_id: RootId,        // §4.1; the corpus root registered by the harness
    pub relative_prefix: String, // POSIX, no leading '/', trailing '/'
}
```

The harness maps SPEC-0004 query filters (§4.5 of SPEC-0004) to this type:

| SPEC-0004 key | Engine field |
|---|---|
| `extensions` | `extensions`, lowercased, dots removed |
| `modified_after` | `modified_after_ns`, RFC 3339 parsed to UTC ns, inclusive |
| `modified_before` | `modified_before_ns`, RFC 3339 parsed to UTC ns, exclusive |
| `folder_prefix` | `FolderFilter { root_id, relative_prefix }`, root resolved from the `Root` returned by `add_root` |
| `min_bytes` / `max_bytes` | `min_bytes` / `max_bytes`, inclusive |

Filter validation is part of the request contract:

- At least one predicate must be present; an all-empty filter is `InvalidInput`.
- An extension is 1–24 ASCII bytes, lowercase `[a-z0-9+_-]`, without a dot or
  separator; the list is deduplicated and sorted.
- `modified_after_ns < modified_before_ns` when both are present.
- `min_bytes <= max_bytes`, and both fit the index's signed byte range.
- `relative_prefix` is nonempty, uses `/`, ends with `/`, has no leading `/`,
  no empty, `.` or `..` segment, and no backslash or NUL.
- `root_id` must name an existing root; otherwise `NotFound`.

#### 9.4.4 Filter report

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FilterKind { Extension, Modified, Folder, Size }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FilterMode { Pushdown, Post }

pub struct FilterApplication {
    pub kind: FilterKind,
    pub mode: FilterMode,
}

pub struct FilterReport {
    /// Pushdown only when every active predicate is Pushdown.
    pub mode: FilterMode,
    /// One entry per active predicate, in FilterKind order.
    pub applications: Vec<FilterApplication>,
    /// Candidates examined by the filter stage before the final limit.
    pub examined: usize,
    /// Candidates satisfying all active predicates before the final limit.
    pub matched: usize,
    /// Hits returned after applying the requested depth.
    pub returned: usize,
    /// True when an eligible lower-ranked hit may have been omitted.
    pub possibly_incomplete: bool,
}
```

`FilterMode::Pushdown` means the predicate was applied inside every enabled
first-stage retriever, before that retriever's candidate cap, so a cap acts on
the already-filtered stream. `FilterMode::Post` means it was applied after
candidate generation or fusion. A mixed request reports `Post` as the aggregate
mode and each predicate's own mode in `applications`.

#### 9.4.5 Search telemetry

This is in-process diagnostic data returned to the caller, not analytics:
nothing is collected, persisted, logged, or sent over a network (P3, ADR-0010).

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryStage { Single } // v1.1 emits only Single

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchStage {
    Filename,
    Lexical,
    Dense,
    Fuse,
    Snippets,
}

pub struct StageTiming {
    pub stage: SearchStage,
    pub duration_ns: u64,       // monotonic clock, nonnegative
    pub items_in: Option<u64>,  // candidate count entering the stage
    pub items_out: Option<u64>, // candidate count leaving the stage
}

pub struct ModelIdentity {
    pub task: String,            // "embedder", "reranker", ...
    pub id: String,              // public model ID
    pub revision: String,
    pub variant: String,         // deployed precision/provider variant
    pub dimension: Option<u32>,
}

pub struct QueryEmbeddingTiming {
    pub duration_ns: u64,
    pub cache_hit: bool,
    pub model: Option<ModelIdentity>,
}

pub struct SearchTelemetry {
    pub schema_version: u16,             // 1
    pub delivery_stage: DeliveryStage,  // Single
    pub total_ns: u64,                  // request entry to response construction
    pub query_embedding: Option<QueryEmbeddingTiming>,
    pub stages: Vec<StageTiming>,       // canonical order, at most one per stage
    pub results_requested: usize,       // effective depth after mode clamping
    pub results_returned: usize,
}
```

#### 9.4.6 Query-embedding probe

```rust
#[derive(Clone, Debug)]
pub enum QueryEmbeddingProbe {
    Available {
        model: ModelIdentity,
        duration_ns: u64,
    },
    Unavailable,
}
```

`Unavailable` is a successful result, not an error: the perf harness reports
`null` with a warning per SPEC-0003 §4.10. An inference failure is
`EngineError::Inference`.

#### 9.4.7 Configuration snapshot

```rust
pub struct EngineConfigSnapshot(/* normalized fields, §9.5.7 */);

impl EngineConfigSnapshot {
    /// Canonical JSON: sorted keys, compact separators, no trailing newline.
    pub fn canonical_json(&self) -> String;
    /// Lowercase SHA-256 of canonical_json()'s UTF-8 bytes.
    pub fn sha256(&self) -> String;
}
```

#### 9.4.8 Errors

§4.3 is unchanged except for one additive variant:

```rust
#[error("metadata unavailable: {0}")] MetadataUnavailable(String),
```

The argument is a metadata field name (`extension`, `modified`, `folder`,
`size`, `model.sha256`), never a path, title, or document content. Existing
variants and their conditions are unchanged.

### 9.5 Behavior details

#### 9.5.1 Mode, depth, and candidates

- `SearchMode::Interactive` clamps as v1 does: `None` means 20, and the request
  is clamped to `1..=50`. Telemetry does not change retrieval.
- `SearchMode::Evaluation` requires `Some(n)` with `1 <= n <= 1000`;
  `None`, `0`, and values above 1,000 are `InvalidInput`. A request is never
  silently clamped in this mode, because clamping would misreport depth.
- `SearchOptions.filters` is valid only with `SearchMode::Evaluation`; filters
  with the interactive mode are `InvalidInput` in v1.1, because product filter
  syntax and UI are out of scope.
- In both modes, every enabled retriever asks for the depth of the
  `RankingConfig` that the engine holds, whatever `n` is (R17), and
  `DepthReport::candidate_depths` records it. `n` only cuts the final list. A
  long list has more snippets to make than one of the application, so its time
  must not be used to claim S1–S5.
- `distinct_documents` is the number of unique `doc_id` values among the
  returned hits. It is a diagnostic, not a depth guarantee; a single document
  may contribute several chunks.
- `requested_hits` is the effective depth after mode clamping; `returned_hits`
  is `response.hits.len()`. `candidate_cap_reached` concerns candidate
  generation, not the final response.
- `candidate_cap_reached` is conservative: true when any enabled retriever
  returned exactly its requested depth, or when any stage truncated the ranked
  pool below the configured depth before the final response. It means "a lower
  ranked eligible hit may exist", not "a lower ranked hit does".
  From step S6.5 of plan `2026-12-25-search-ranking` on (SPEC-0010-R94), for the full text and the vectors the first of
  these cases reads: the retriever returned twice its depth, or its list holds as many places as its depth;
  neither the limit of one file (rule 2) nor the passage cap of the document layer (SPEC-0010-R23) makes it true. From
  step S6.7 on it is also true when the full text read only the newest passages of a search for common words
  (SPEC-0010-R95).
- Hits are unique by `chunk_id`; duplicates are removed before ranking output.
  Chunks from the same document remain separate hits, so `distinct_documents`
  can be smaller than `returned_hits`. Document-level aggregation stays out of
  scope (§9.2).
- Fewer hits than requested is not an error by itself. It is complete when a
  cap was not reached; it is potentially incomplete when one was.

#### 9.5.2 Deterministic order

The total order is:

1. the number of the codes of the query that the file has, most first (SPEC-0010-R88);
2. `score` descending, comparing the values as computed, before they are rounded;
3. the newer file, the better path, the full path, then the start, the end, and the ordinal of the passage
   (SPEC-0010-R89).

Scores are finite; a non-finite score is an engine bug and an `Internal` error,
never a silent reordering. The v1 golden contract already allows items whose
scores tie within tolerance to swap (R3); this rule makes that tie order
defined. No hash and no database identifier decides it.

#### 9.5.3 Telemetry

- Stages are timed at the same boundaries as the §5.3 spans. A stage that did
  not run is omitted; no zero-filled row is invented. Each stage appears at
  most once and in the enum order listed in §9.4.5.
- `total_ns` uses a monotonic clock and covers request entry through response
  construction, including snippets. `duration_ns` is per stage. Durations are
  variable by nature; only their structure and meaning are stable.
- `query_embedding` is present when the semantic channel embeds the query. A
  search-cache hit sets `cache_hit = true`; the duration then covers lookup and
  reuse. `search_with` never populates the cache differently because telemetry
  is on.
- Enabling telemetry must not alter hits, scores, order, filter results, or
  errors. A test compares the `SearchResponse` from otherwise identical calls.
- `delivery_stage` is always `Single` in v1.1. `Instant`, `Hybrid`, and `Refined`
  belong to API v2 and are never fabricated; adding them bumps
  `schema_version`.
- No telemetry field carries query text or a query hash, document ID, title,
  snippet, path, file name, absolute root, process command line, or user data.
  Counts, durations, stage names, and public model identity are the whole
  vocabulary. `ModelIdentity::id` is the manifest's public model identifier; a
  filesystem path is never used as a model ID. The engine does not persist
  telemetry, install a subscriber, or change logging.

#### 9.5.4 Query-embedding probe

- Bypasses the query-embedding cache and does not create or refresh an entry.
- Performs exactly one batch-1 embedding of `text`, so the perf harness can
  report query-embedding latency separately from indexing throughput
  (SPEC-0003 §5.5 step 5).
- Returns only duration and model identity. The vector and text are dropped;
  neither is logged or exposed in an error.
- `Unavailable` when no semantic model is active; an inference failure is a
  typed `Inference` error.
- Running the probe must not change a later search's hits. Session warm-up is
  permitted; results and cache contents are not.

#### 9.5.5 Metadata filters

All active predicates are ANDed. Predicate semantics:

- **Extension.** Compare the lowercase indexed file extension without a leading
  dot against the set. Matching is exact; `pdf` does not match `.pdf` or
  `application/pdf`. For rendered corpus files this is the output file suffix,
  so a scanned PDF still has `pdf` even when the corpus `format` is
  `scanned-pdf`; the corpus `format` field is not consulted. A document whose
  extension is empty when an extension predicate is active is unavailable
  metadata (R23), not a non-match.
- **Modified time.** Compare the indexed UTC timestamp in nanoseconds.
  `modified_after_ns` is inclusive; `modified_before_ns` is exclusive, matching
  SPEC-0004 §4.5. A document with no representable timestamp (including the
  legacy zero sentinel) is unavailable metadata when a date predicate is active.
- **Folder.** Normalize the indexed path to `/`, make it relative to the named
  root, and require a bytewise prefix match with `relative_prefix`. The
  trailing `/` makes matching segment-complete: `a/b/` matches `a/b/c.txt`, not
  `a/bc.txt`. A document outside the root is a non-match. Symlink resolution
  follows the indexed canonical root; `..` is rejected at validation.
- **Size.** Compare the indexed file size in bytes. Both bounds are inclusive.
  A negative or absent size is unavailable metadata.
- Filters do not rewrite scores. In `Post` mode, the surviving hits keep their
  relative order from the unfiltered ranking. In `Pushdown` mode, candidate
  ranks and therefore fused scores may legitimately differ because retrieval
  sees only matching documents; the report says so.
- Filters apply to the candidate pool before the final `limit` truncation.
  Filtering the already-truncated top-`n` list is prohibited, because it hides
  starved depth (R22, SPEC-0003 R32).
- An evaluation query with filters is still evaluated against the unfiltered
  qrels; filtering constrains retrieval, not relevance. Matching metadata is
  necessary but not sufficient for a positive grade (SPEC-0004 §4.5).

#### 9.5.6 Filter reporting and truncation

- `applications` has one entry per active predicate. The aggregate `mode` is
  `Pushdown` only if every entry is `Pushdown`.
- `examined` counts candidates the filter stage saw before the final limit;
  `matched` counts those satisfying every predicate; `returned` is
  `min(matched, requested_hits)`. In `Pushdown` mode `examined` is the filtered
  stream that ranking saw, so it may equal `matched`.
- `possibly_incomplete` is exactly
  `depth.candidate_cap_reached && filter.matched < depth.requested_hits`. It is
  false when retrieval examined every eligible candidate and the filter simply
  matched fewer than requested. A filter that matches nothing returns `Ok` with
  zero hits; it is "possibly incomplete" only when a cap was reached. This is
  the fail-closed signal for SPEC-0003 §5.1.
- `DepthReport::returned_hits` and `FilterReport::returned` are equal for a
  filtered request.
- Consumer rule: `seeky-bench` fails `INSUFFICIENT_DEPTH` before writing a
  quality artifact when `possibly_incomplete` is true and `returned` is below
  the largest metric cutoff, and it never treats a starved list as a quality
  result. `distinct_documents` is recorded as a diagnostic; document-depth
  guarantees belong to a later document-layer spec, not this extension.

#### 9.5.7 Configuration snapshot

`EngineConfigSnapshot` covers every engine-owned setting that can change
ranking, filter behavior, or a measured search latency. The JSON shape is:

```json
{
  "schema_version": 1,
  "search": {
    "default_limit": 20,
    "interactive_max_hits": 50,
    "evaluation_max_hits": 1000,
    "candidate_depths": {"filename": 40, "lexical": 80, "dense": 80},
    "fusion": {"kind": "rrf", "k": 60.0,
               "weights": {"filename": 1.0, "lexical": 1.0, "dense": 1.0}},
    "document": {"enabled": false, "passages_per_document": null},
    "rerank": {"enabled": false, "depth": null, "token_budget": null},
    "diversity": {"enabled": false, "lambda": null},
    "snippets": {"enabled": true},
    "query_cache": {"enabled": false, "capacity": null},
    "filters": {
      "pushdown": ["extension", "modified", "folder", "size"],
      "post_fallback": true,
      "metadata_fields": ["extension", "modified", "folder", "size"]
    }
  },
  "models": [],
  "execution": {
    "provider": "cpu",
    "intra_op_threads": 1,
    "inter_op_threads": 1,
    "query_batch": 1
  }
}
```

The values above illustrate the current v1 implementation; they are not new
defaults and change only with a benchmark report. Keys, types, ordering, and
exclusions are normative. An active model adds one entry per model, sorted by
task then ID:

```json
{"task": "embedder", "id": "<public-id>", "revision": "<revision>",
 "variant": "<precision/provider variant>", "dimension": 384,
 "sha256": "<64 lowercase hex>", "provider": "cpu",
 "preprocessing": "<recipe-id>"}
```

- Canonical JSON means sorted keys, compact separators, UTF-8, no trailing
  newline, and shortest round-trippable numbers (SPEC-0003 §4.9, SPEC-0004
  §4.1). Arrays have a fixed order: models by `(task, id)`, filter lists in
  `FilterKind` order.
- `sha256` is the lowercase digest of those exact bytes. Two engines with the
  same effective configuration produce the same JSON and hash; changing any
  semantic value or active model's bytes changes it.
- Excluded: data, resource, model, database, NPU IR, PDFium, output, cache, and
  temp paths; credentials; timestamps; logging destinations; host name, user
  name, and environment identity. Model IDs remain public identifiers; a
  filesystem path is never used as a model ID, even when a model was loaded from
  a file.
- An active model without a content hash makes `config_snapshot` fail with
  `MetadataUnavailable("model.sha256")`. A lexical-only engine reports
  `"models": []`.
- The harness owns evaluation settings that the engine does not: requested
  limit, metric cutoffs, seed, `code_enabled`, and split. It merges the engine
  snapshot with those values and hashes the combined canonical document, as
  SPEC-0003 R16 requires. `EngineConfigSnapshot::sha256()` is a component, not
  a replacement for that combined `config_hash`.

#### 9.5.8 Consumption by `seeky-bench` and `seeky-eval`

The implemented `seeky-eval` API (WP-1.1) is used directly; no metric is
reimplemented:

- Parse `Query::filters` (`Option<serde_json::Value>`) into `MetadataFilter`
  before opening the engine; unknown or malformed keys are `EvalError` `SCHEMA`.
  Resolve the corpus root to the `RootId` returned by `add_root` during `index`,
  or found by exact path through `list_roots` during `eval`.
- Call `search_with` with `SearchMode::Evaluation`, `limit = Some(--limit)`,
  the parsed filter, and telemetry for `perf` or a diagnostic eval run.
- Map `SearchHit.path` to a document with `Dataset::document_by_path` after
  normalizing separators and stripping the corpus root; a miss or an
  out-of-root path is an error and the path never enters a report.
- Build the document run from the first rank per document. For the passage run,
  build `seeky_eval::ChunkHit` from each hit (`start_char`/`end_char` from
  `SearchHit.start`/`end`, checked nonnegative and `start < end`; `page` from
  `SearchHit.page`, checked into `u32`) and call `map_chunk_run`, which uses
  `Dataset::map_chunk_to_passage`. Count `unmapped_chunks` from its result.
- Apply the `INSUFFICIENT_DEPTH` rule of §9.5.6 and SPEC-0003 §5.1 before
  writing artifacts.
- Use `SearchTelemetry` for `PerformanceReport::search` stage rows and
  `probe_query_embedding` for `query_embedding` latency; a null model is
  `Unavailable`, never a fabricated zero.
- Put `config_snapshot().canonical_json()` into the combined config document
  written as `config.snapshot.json`, and hash that combined document for
  `system.config_hash`.

#### 9.5.9 Privacy, concurrency, and side effects

- The new surface is local and in-process. No telemetry, analytics, network
  call, persisted history, or identifier is introduced; "telemetry" here means
  timing records returned to the caller (P3, ADR-0010).
- No new lock is held across inference or user-file I/O. The probe uses the
  existing inference synchronization; it does not remove the v1 concurrency
  limitations (SPEC-0002 §5.2, audit A7).
- No engine crate gains a Tauri or UI dependency; the shell does not call the
  new methods (ADR-0015).
- Evaluation depth may be slow and memory-heavy by design. It is not a product
  path and is never budget-eligible; interactive latency is unchanged.

### 9.6 Acceptance

#### 9.6.1 Tests to write first

Write these before the implementation, hardware-free unless marked, with the
requirement ID in the name or a doc comment. Use temporary directories, fixed
fixtures, and no network.

| Test | Requirement IDs |
|---|---|
| `eval_depth_accepts_1000_and_rejects_1001` | R17 |
| `the_first_results_do_not_depend_on_the_requested_quantity` | R17 |
| `depth_report_counts_distinct_documents_and_cap` | R17 |
| `interactive_search_keeps_v1_depth_clamp` | R17, R25 |
| `repeated_search_is_byte_identical` | R18 |
| Property: `candidate_insertion_order_does_not_change_ranking` | R18 |
| `ties_prefer_the_newer_file` | R18: the order of equal scores (SPEC-0010, §5.9) |
| `telemetry_records_each_executed_stage_once` | R19 |
| `telemetry_does_not_change_hits_or_filter_outcome` | R19 |
| `telemetry_omits_query_document_and_path_fields` | R19, R25 |
| `search_with_emits_telemetry_schema_2` (the delivery stage is `single`) | R19 |
| `query_embedding_probe_is_batch_one_and_uncached` (fake embedder) | R20 |
| `query_embedding_probe_reports_unavailable_without_model` | R20 |
| `query_embedding_probe_does_not_change_search_results` | R20 |
| `extension_filter_matches_case_insensitively_and_exactly` | R21 |
| `modified_filter_uses_inclusive_after_and_exclusive_before` | R21 |
| `folder_filter_matches_complete_root_relative_segments` | R21 |
| `size_filter_uses_inclusive_bounds` | R21 |
| `combined_filters_are_conjunctive` | R21 |
| `interactive_filters_are_rejected` | R21, R25 |
| `filter_report_records_pushdown_and_post_per_predicate` | R22 |
| `post_filter_examines_pool_before_limit_truncation` (and the survivors keep their order) | R22 |
| `post_filter_at_configured_depth_is_possibly_incomplete` | R22 |
| `filtered_search_at_exhausted_depth_is_complete` | R22 |
| `filtered_search_with_no_matches_is_empty_success` | R22 |
| `missing_filter_metadata_is_metadata_unavailable` | R23 |
| `malformed_filter_is_invalid_input` | R23 |
| `unknown_filter_root_is_not_found` | R23 |
| `filter_error_names_field_not_path` | R23, R25 |
| `config_snapshot_is_canonical_and_stable` | R24 |
| `config_snapshot_is_path_independent` | R24 |
| `config_snapshot_changes_when_semantic_setting_changes` | R24 |
| `config_snapshot_requires_active_model_hash` | R24 |
| `config_snapshot_contains_no_paths_or_user_data` | R24, R25 |
| `v1_search_results_and_payload_are_unchanged` | R25 |
| `new_outputs_contain_no_content_or_paths` | R25 |
| `v1_1_methods_are_not_shell_commands` (inspection) | R25 |
| Existing `golden_lexical` and `golden_hybrid_cpu` (`hw-tests`) | R3, R25 |

#### 9.6.2 Gates and compatibility

- No new benchmark gate and no quality claim. The extension makes Q3
  Recall@100 and SPEC-0003 §3.2 performance metrics measurable; WP-1.7/B0 owns
  their evidence and ADR budget locking.
- The §4.1 JSON payloads are unchanged. The candidate depths are those of the
  `RankingConfig` in both modes (R17, v0.20).
- Evaluation depth and filters are not eligible for S1–S5 or any product
  budget. `perf` measures the interactive path through
  `search_with(..., SearchMode::Interactive)`.
- No new dependency, model, or inference engine. If an implementation needs
  one, stop and report rather than adding it.
- Green: `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings` with and without
  `hw-tests`, `cargo test --workspace`, `cargo test --workspace --features hw-tests -- --test-threads=1`,
  and `cargo deny check`. No TypeScript change is expected.

#### 9.6.3 Inspection

- `apps/desktop` contains no `search_with`, `probe_query_embedding`, or
  `config_snapshot` call and no new command (R25).
- `SearchResponse`, `SearchHit`, `EngineStatus`, and their serde shapes are
  unchanged (R25).
- Telemetry, snapshots, and errors contain no content, titles, paths, query
  text, or user data (R19, R24, R25).
- No engine crate depends on `tauri`; no new dependency appears (R25,
  SPEC-0001).
- No new lock is held across inference or user-file I/O (§5.2).

### 9.7 Risks and open questions

None of these conflicts with the vision, an accepted ADR, or the methodology.
The maintainer accepted every proposal below as written on 2026-11-27.

| # | Item | Proposal | Decides | Blocking |
|---|---|---|---|---|
| 1 | Tie-break uses the v1 document ID, which is derived from the indexed path, so equal-score order can differ across roots or machines. | Guarantee determinism for a fixed index and root only; SPEC-0003 repeat runs use one data directory. A corpus-relative tie-break can replace it in a later API version. | Maintainer | No |
| 2 | Evaluation `limit` counts ranked hits, not distinct documents; repeated chunks can make `distinct_documents` smaller than the cutoff. | Report both; the harness fails closed on caps, and document-layer aggregation stays out of scope. Confirm that Recall@100 is measured on the deduplicated document run as SPEC-0003 §5.1 already defines. | Maintainer | No |
| 3 | "Pushdown" is only meaningful if the predicate is applied before each retriever's cap; a filter applied to a fused candidate pool is post with residual depth risk. | Report `Post` unless every predicate meets the pushdown definition; never claim pushdown for a pool-level filter. | Implementer + maintainer | No |
| 4 | The engine snapshot is one component of SPEC-0003's combined config hash. | Harness merges engine snapshot plus evaluation settings and hashes the combined canonical JSON; the engine digest is recorded but not called `config_hash`. | Maintainer | No |
| 5 | The PoC may have an active model without a manifest hash. | Hash the deployed model bytes; if unavailable, fail `config_snapshot` with `MetadataUnavailable("model.sha256")`; lexical-only runs report no models. | Implementer | No |
| 6 | Adding `MetadataUnavailable` to `EngineError` changes a public enum. | Additive variant only; no existing variant, message condition, or shell mapping changes. | Maintainer | No |
| 7 | Effective thread counts in the snapshot can differ across hardware, so the same logical configuration hashes differently. | Include effective values; comparisons already require the same hardware tier and environment (SPEC-0003 R28/R29). | Maintainer | No |
| 8 | A corpus root may be nested under another indexed root, making a folder predicate's root ambiguous. | The harness registers the dataset root itself and passes that exact `RootId`; the engine never guesses among roots. | Implementer | No |
| 9 | Old indexes can have empty extensions or zero timestamps. | Fail closed with `MetadataUnavailable` when the predicate needs them; do not silently exclude or backfill. | Implementer | No |
| 10 | Telemetry stage boundaries need refactoring the PoC search function. | Reuse the §5.3 span boundaries; if a boundary cannot be measured without changing behavior, omit that stage rather than inventing a value. | Implementer | No |
| 11 | A SPEC-0004 `extensions` filter could mean the file suffix or the corpus `format`; they differ for `scanned-pdf` and `scanned-image`. | Filter the indexed file suffix (the user's `ext:` intent); the harness validates that every declared filter token is a real suffix in the corpus. Change the definition only if the maintainer reads `format` as normative. | Maintainer | No |

## 10. API v2 progressive search

> **Amended by v0.20 (ADR-0105).** This section was written while `search` and
> `search_with` kept the order of the first prototype. Since v0.20 they run the
> pipeline of a session (R69). Their signatures, clamp, errors, filter rules, and
> payloads did not change; their hits, scores, order, and candidate depths did, once,
> with new golden files.

> **Status: Accepted 2026-11-29 (delegated, ADR-0029) and implemented by
> WP-4.3.** §1–§9 are the binding Implemented v1/v1.1 contract and are not
> changed, except for the narrow R25 amendment declared in §10.3 and the
> `start_search` transport exception in §4.4. §10 is additive, keeps every
> v1/v1.1 search-result, command, and golden contract, and declares the
> versioned v1.1 diagnostics/snapshot bumps and the additive
> `EngineError::SearchBusy` variant of §10.5.9.

### 10.1 Problem and goal

v1 and v1.1 expose one blocking `search`/`search_with` call: the caller waits for
the last stage and cannot see, cancel, or budget the intermediate work. The
product promise is the opposite ([vision](../product/vision.md) §2, "Instant
before perfect"; P4: latency is an architectural requirement):
filename/lexical hits in tens of milliseconds, then the hybrid ranking, then the
refined list, and — when a reranker is deployed — a reordered pass under S6
([ADR-0027](../adr/0027-progressive-reranking-budget.md)). Phase 7 (WP-7.3)
cannot start without a transport that delivers those lists, and the S1–S4/S6
gates cannot be measured without per-stage emission.

v2 therefore adds **progressive search sessions**: start, next, cancel. A
session runs the SPEC-0010 pipeline once and delivers each emission as a
complete, ordered result list with typed stage events, timings, capabilities,
and filter/depth reports. A new query supersedes the old one; cancellation is
immediate from the caller's viewpoint; a slow consumer paces only its own
session; an optional stage that fails degrades instead of failing the query. The
blocking methods stay exactly as they are, so `seeky-bench` artifacts and the
existing shell keep working while WP-7.3 migrates the UI.

The same amendment closes three cross-spec asks that v1 recorded as "API v2,
WP-4.3": the provisioner capabilities on result-carrying updates
(SPEC-0013-R31), the structured snippet payload (SPEC-0011-R31), and the
`IndexControl` publication (SPEC-0007 §4.5). It also adds the ranking-config
plumbing that WP-4.1/WP-4.4/WP-4.8 recorded as remaining, bumps the
`EngineConfigSnapshot` schema to carry the authoritative `RankingConfig`, and
defines the query-embedding LRU that WP-4.3 names.

Done means: a caller can start a search, receive Instant → Hybrid → Refined (→
Reranked) as ordered full lists, cancel within S4 without a stale update
arriving afterwards, run two sessions with the same inputs and get byte-identical
emissions, and see every S1–S3/S6 timing in the update itself; and none of that
changes a v1 search result, command payload, or the committed golden snapshot.
The declared v1.1 diagnostics/snapshot bumps, the additive error variant, and
the §4.4 transport exception are the whole of §10.5.9's v1.1 impact.

### 10.2 Scope

- **In:**
  - The session payload types in `seeky-core` (`SessionId`,
    `SearchSessionOptions`, `Supersession`, `SearchUpdate`, `HitSnippet`,
    `QueryCacheConfig`) and the handle/outcome/error types in `seeky-engine`
    (`SearchSession`, `SearchPoll`, `SessionOutcome`, `SessionError`).
  - `Engine::start_search`, `SearchSession::{next, next_timeout, cancel}`,
    `Engine::{ranking_config, set_ranking_config, query_cache_config,
    set_query_cache, clear_query_cache, capabilities, index_control}`.
  - A progressive emission seam in `seeky-search` that the engine drives. Its
    crate-internal signature is not normative; the emission order, the stage
    sets of SPEC-0010 §5.1, and the final-emission equality of R37 are.
  - Emission content: full v1-shaped `SearchResponse` lists, SPEC-0010
    `RankingEvent`s, per-emission `DepthReport`/`FilterReport`, telemetry,
    capabilities, timing, and the structured snippet projection of SPEC-0011.
  - Cancellation and supersession tokens, bounded delivery, admission limits,
    fail-open rules, typed terminal errors, privacy, and spans.
  - `EngineConfigSnapshot` schema 2: the authoritative `RankingConfig` and the
    effective delivery, limit, query-cache, filter, model, and execution keys.
  - Three shell commands: `start_search`, `cancel_search`, `get_capabilities`.
  - Publishing `IndexControl` on `Engine` verbatim, as SPEC-0007 §4.5 asks;
    its behavior, scope, events, and errors stay SPEC-0007's.
- **Out (and where it is handled instead):**
  - The stage algorithms, stage order, and stage outputs themselves →
    SPEC-0010 (§5.1 is quoted, not redefined).
  - Snippet extraction, scoring, windows, and highlights → SPEC-0011; v2 only
    projects the `Snippet` it produces.
  - Storage generations, `ReadSnapshot`, and promotion → SPEC-0006.
  - Provisioning state and `ProvisionCapabilities` → SPEC-0013; v2 forwards
    them unchanged.
  - Ranking values and their owners → SPEC-0010 §4.2; v2 adds no ranking knob
    and changes no default.
  - UI rendering, stable focus, keyboard navigation, and string catalogs →
    SPEC-0014 v2 (WP-7.3–WP-7.7).
  - A unified `Engine::subscribe` over index, provisioning, and capability
    events. The two streams already exist (`IndexControl::subscribe`,
    `ProvisionEventSink`), the shell composes them, and adding a third would
    duplicate SPEC-0007/SPEC-0013 (§10.7 Q12).
  - `Engine::search_ranked`/`RankedOutcome`/`RankingDiagnostics`
    (SPEC-0010-R58). It is a separate additive v1.2 evaluation surface per
    decision-log D-0030; v2 only supplies the `RankingConfig` plumbing (R43) it
    needs, and does not absorb it.
  - A second ranking implementation, a new inference engine, or a network path.
  - Persisted search history → §11 (ADR-0045, WP-7.10). A v2 session still
    persists nothing (R36): `search`, `search_with`, and `start_search` do not
    write a history row.

### 10.3 Requirements (EARS)

Open until accepted; each row is implemented by WP-4.3 unless it names another
owner. The status column reads `Open` for every v2 row.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0002-R26 | When `Engine::start_search` is called with a valid request and options, the engine shall create exactly one session with a fresh, process-local, monotonic `SessionId` and return a `SearchSession` handle that is `Send + Sync`; the id shall not be derived from query text, index content, or user data, and dropping the handle shall cancel the session. | unit `session_is_send_sync`; unit `session_ids_are_opaque_and_monotonic`; unit `dropping_a_session_cancels_it` | Open |
| SPEC-0002-R27 | If the request or options are invalid, then `start_search` shall return the typed `EngineError` of §4.3/§9.4.8 without creating a session, starting a worker, or cancelling any active session; when `Supersession::CancelActiveInteractive` is set, the engine shall cancel the previous interactive session only after validation succeeds, and combining it with `SearchMode::Evaluation` shall fail with `InvalidInput`. | unit `invalid_start_creates_no_session`; unit `invalid_start_does_not_cancel_active_session`; unit `supersession_happens_only_after_validation`; unit `evaluation_session_rejects_supersession` | Open |
| SPEC-0002-R28 | The engine shall deliver `Instant` first, `Hybrid` when the effective stage budget (the query class's budget capped by `stop_after`) reaches Hybrid or Refined, `Refined` when it reaches Refined, and `Reranked` only when the budget allows reranking, the reranker is enabled and available, and the rerank pass is not skipped; it shall deliver each emission at most once, with strictly increasing `sequence`, `is_final = true` exactly on the last update, and exactly one terminal outcome, exposed as `Finished` on every poll after the last update. | integration `instant_is_always_the_first_emission`; integration `emissions_follow_the_stage_budget` (one case per budget); unit `stop_after_only_lowers_the_budget`; unit `no_reranked_emission_without_a_reranker`; unit `final_flag_marks_the_last_update`; unit `terminal_outcome_is_created_once_and_repeats` | Open |
| SPEC-0002-R29 | Every update shall carry the complete ordered result list of its emission as the unchanged v1 `SearchResponse`, never a diff; `chunk_id` and `doc_id` shall be stable for a hit across the session's emissions, so the shell can keep focus by identity, and the engine shall not renumber identities between emissions. | unit `each_update_carries_the_full_list`; unit `hit_identity_is_stable_across_emissions`; unit `update_response_is_the_v1_shape` | Open |
| SPEC-0002-R30 | Within one emission, each stage shall execute and be reported at most once, in the canonical order of SPEC-0010 §5.1; no stage shall be reported in an emission that §5.1 does not assign to it, and across emissions only the stages §5.1 names twice may execute again — `Retrieve` (filename/lexical in `Instant`, dense in `Hybrid`) and `Document` (`Instant`, `Hybrid`); no other stage shall repeat. `Snippets` is also a stage of `Instant` and `Hybrid` (ADR-0111, SPEC-0010 §5.1) and one of those that repeat. | unit `stages_are_canonical_and_unique_per_emission` (instrumented hooks); unit `stage_repeats_only_where_spec_0010_names_them` (Retrieve, Document, Snippets); unit `retrieve_repeats_in_instant_and_hybrid_only`; unit `document_repeats_in_instant_and_hybrid_only`; unit `event_emission_matches_the_update_stage`; integration `stage_events_match_spec_0010_order` | Open |
| SPEC-0002-R31 | The session shall hand updates to the consumer through a bounded buffer of at most two undelivered updates per session, and the consumer's `next`/`next_timeout` calls shall be the only pacing; the worker shall not hold a store read snapshot, the index lock, the single-writer lock, or the inference lock across an inference call or while an update is undelivered, and a stalled consumer shall stall only its own session — never indexing, another session, or a store write — with no unbounded update history or thread growth. From step S6.2 of plan `2026-12-25-search-ranking` on (R82), the query is embedded beside the first searches, on a thread of its own: that thread holds no read snapshot and no lock while the model runs, the worker holds none while it waits for the vector, and the threads of the other searches may read meanwhile. | integration `stalled_consumer_does_not_block_the_writer`; integration `stalled_consumer_does_not_stall_another_session`; unit `handoff_buffer_is_bounded_to_two_updates`; integration `a_running_embedding_holds_no_read`; unit `no_lock_is_held_across_delivery_or_inference`; from S6.2: `the_quick_list_does_not_wait_for_the_model` (R82) | Open |
| SPEC-0002-R32 | `SearchSession::cancel` shall be non-blocking and idempotent, shall discard undelivered updates, and shall guarantee that after it returns the session delivers no further `Update`; the next call to `next` shall return `Finished(SessionOutcome::Cancelled { .. })`; the worker shall observe its `CancelToken` at every stage boundary and before every reranker or snippet micro-batch, stop producing results, and release its slot; cancellation shall not mutate the index, the query cache beyond a completed embedding, or any other engine state, and shall never be reported as a failure. From step S6.4 on (R83), the worker also stops inside a statement of SQLite and inside the scan of the vectors. | unit `cancel_is_non_blocking_and_idempotent`; unit `no_update_after_cancel_returns`; unit `cancel_discards_queued_updates`; unit `cancel_is_polled_at_every_stage_boundary`; integration `cancel_does_not_change_index_or_cache`; gate S4; from S6.4: `a_superseded_search_starts_no_model_call` (R83) | Open |
| SPEC-0002-R33 | While an interactive session is active, a new interactive session started with `Supersession::CancelActiveInteractive` shall supersede it: the superseded session shall deliver no update after the new `start_search` returns, shall terminate `Superseded { by }`, and shall not execute its remaining stages; evaluation sessions shall never be superseded, and at most one interactive session shall be active per engine. | integration `new_interactive_query_supersedes_the_old_one`; unit `superseded_session_emits_nothing_after_the_new_start`; unit `supersession_does_not_affect_evaluation_sessions`; unit `at_most_one_interactive_session_is_active` | Open |
| SPEC-0002-R34 | The engine shall admit at most four visible sessions and keep at most eight live session workers (visible plus cancelled-but-retiring); when either limit is reached, `start_search` shall return `EngineError::SearchBusy` without creating a session; a visible slot shall be released on `Finished`, and a retiring worker shall stop holding its slot when it observes cancellation, so rapid typing cannot create unbounded threads. From step S6.4 on (R83), a superseded session does not count for the limit of eight; all live workers together are at most 32. | unit `fifth_concurrent_session_is_search_busy`; unit `live_worker_count_is_capped_at_eight`; unit `slot_is_released_after_finish`; unit `cancelled_sessions_retire_their_workers`; from S6.4: `replaced_searches_do_not_make_the_engine_busy` (R83) | Open |
| SPEC-0002-R35 | The session shall terminate exactly once as `Completed`, `Cancelled`, `Superseded`, or `Failed`; an absent, failing, over-budget, or skipped optional stage (dense, reranker, snippet scorer) shall degrade to the previous ordering, be reported in `events` or `capabilities`, and never fail the session; a required failure (store read, index contract violation, unavailable generation, malformed index data, stage panic) shall terminate `Failed` with the typed `SessionError` of §10.4.3, leave every earlier update valid, and leave the engine usable; an empty result list shall be a successful emission, never an error. | integration `optional_stage_failures_degrade_and_complete` (fake dense, reranker, scorer errors); integration `required_failure_is_typed_and_keeps_earlier_updates`; unit `empty_results_are_a_successful_emission`; unit `stage_panic_terminates_without_poisoning_the_engine` | Open |
| SPEC-0002-R36 | The session ids, stage events, telemetry, errors, outcomes, spans, and configuration hashes shall contain no query text or query hash, document or passage text, title, file name, root or file path, data-directory path, or user identity; a hit shall carry exactly the v1 `SearchHit` fields (which include title, path, extension, and snippet) and no additional user data; the session shall introduce no network call, no persistence of queries or results, and no telemetry collection. | unit `session_metadata_contains_no_query_or_path` (sentinel corpus and query); unit `session_spans_and_errors_contain_no_sentinels` (capturing subscriber); unit `hit_fields_are_exactly_the_v1_set`; inspection `no_network_or_persistence` | Open |
| SPEC-0002-R37 | For a fixed index generation, `RankingConfig`, query, filter, fixed component outcomes, and no `stop_after` cap, the final update's hits, scores, and order shall equal the blocking `seeky-search` ranking pass over the same inputs, including the total order of SPEC-0010-R8; a session shall not be a second ranking implementation. | integration `final_emission_equals_blocking_ranking_pass`; unit `final_emission_tie_order_is_total_and_stable`; integration `progressive_and_blocking_agree_with_a_fake_model` | Open |
| SPEC-0002-R38 | For a fixed index generation, configuration, query, filter, and fixed component outcomes, two sessions in one process shall deliver the same number of updates with identical hit lists, scores, orders, event lists, and stage names; a session replayed from the committed fixture shall produce the same bytes; only a decision taken from measured time may change the emitted ordering, and it shall be reported in `events`. | integration `two_sessions_are_identical`; integration `session_emissions_match_the_committed_fixture`; unit `timing_decisions_are_reported_not_implicit` (inherits SPEC-0010-R7) | Open |
| SPEC-0002-R39 | For every hit with a snippet in an emission (R80), the update shall carry exactly one `HitSnippet` aligned to that hit, projecting SPEC-0011's `Snippet` (`start_utf8`, `end_utf8`, `highlights`, both truncation flags, `locator`, `strategy`) without duplicating the text, which shall remain exactly `SearchHit.snippet`; each highlight shall be a valid UTF-8 byte range into that string, and no markup, HTML, or generated text shall be added. | unit `snippet_details_align_one_to_one_with_hits`; unit `highlight_ranges_are_valid_into_the_hit_snippet`; unit `snippet_payload_adds_no_markup_or_duplicate_text` | Open |
| SPEC-0002-R40 | Every update shall carry the provisioner's `ProvisionCapabilities` unchanged (SPEC-0013-R31), and the engine shall publish `Engine::capabilities`; a stage that cannot run because a capability is not ready shall be reported as absent or degraded rather than as an error, and a `Reranked` emission shall never be fabricated when no reranker model is active. | integration `capability_flags_are_reported_on_every_stage`; unit `capabilities_equal_the_provisioner_value`; unit `no_fabricated_reranked_emission` | Open |
| SPEC-0002-R41 | No v1 or v1.1 command, shape, or error shall change: `Engine::search` and `Engine::search_with` keep their filter outcomes and errors, and their hits, scores, and order are those of R69 (amended v0.20, ADR-0105); `SearchRequest`, `SearchOptions` (no new field), `SearchResponse`, `SearchHit`, `EngineStatus`, `EngineConfig`, `EngineEvents`, and the §4.4 payloads (with the single §4.4 v2 transport exception) keep their v1 shapes, except the optional fields of R71 to R73; and `golden_lexical`/`golden_hybrid_cpu` pass with the committed snapshot of their baseline (§5.5). The versioned v1.1 diagnostics and the v1 error enum change once, only as §10.4.2/§10.4.4/§10.4.6 define: `SearchTelemetry.schema_version` 1→2 with the extended `SearchStage`/`DeliveryStage` sets, `EngineConfigSnapshot` schema 1→2 with the `ranking` object, and `EngineError::SearchBusy`; the v1.1 config baseline is invalidated by design, and this section amends R25 for exactly those diagnostics, snapshot, and enum surfaces. | existing `v1_search_results_and_payload_are_unchanged`, `golden_lexical`, `golden_hybrid_cpu` (`hw-tests`); unit `v1_1_search_with_signature_is_unchanged` (compile-time); unit `search_with_emits_telemetry_schema_2`; unit `search_with_telemetry_keeps_single_and_the_extended_stage_set`; unit `config_snapshot_reports_schema_2`; unit `config_snapshot_hash_is_stable_within_schema_2`; unit `search_busy_is_additive_and_only_from_start_search`; inspection `search_options_has_no_new_fields` | Open |
| SPEC-0002-R42 | `EngineConfigSnapshot` shall report `schema_version = 2` — the declared v1.1 bump of R41 — one authoritative `ranking` object (`version`, lowercase SHA-256, and the canonical `RankingConfig` document), and the effective delivery/session, limit, query-cache, filter, model, and execution keys of §10.4.6, without duplicating a ranking or snippet knob outside `ranking.config`; it shall keep the canonical-JSON, path-independence, and no-content rules of R24, and shall change when any effective ranking or snippet value or active model changes. | unit `config_snapshot_v2_shape_is_normative`; unit `config_snapshot_v2_is_path_independent_and_stable`; unit `config_snapshot_v2_changes_with_ranking_or_snippet`; unit `config_snapshot_v2_has_no_duplicate_ranking_keys`; unit `config_snapshot_reports_schema_2`; unit `rerank_pack_is_described_as_the_model_it_loads`; integration `config_snapshot_names_the_reranker_that_a_search_runs_with`; inspection `config_snapshot_v1_fixture_is_not_compared_across_the_bump` | Open |
| SPEC-0002-R43 | `Engine::ranking_config` shall return the effective configuration and `set_ranking_config` shall validate it with `RankingConfig::validate` before applying, apply atomically to sessions started afterwards, leave a running session on the configuration it started with, and record that session's `config_version` and `config_hash` in every update; an invalid configuration shall return `InvalidInput` naming only the field and shall change nothing. | unit `set_ranking_config_applies_to_new_sessions_only`; unit `invalid_ranking_config_names_the_field_and_changes_nothing`; unit `updates_carry_the_session_config_hash`; integration `bench_can_run_two_configs_without_restart` | Open |
| SPEC-0002-R44 | The engine shall keep a process-local query-embedding LRU bounded by `QueryCacheConfig.capacity`, keyed by the active vector-space identity and a digest of the query, retaining no plaintext query; it shall be cleared when the model, space, or cache configuration changes and on `clear_query_cache`; a hit shall not change hits, scores, order, filter outcome, or errors and shall report `cache_hit = true`; `probe_query_embedding` shall still bypass and not populate it; a disabled cache shall perform no lookup and no insert. | unit `query_cache_hit_does_not_change_results`; unit `query_cache_key_includes_the_space_identity`; unit `query_cache_retains_no_plaintext_query`; unit `query_cache_is_bounded_and_clearable`; unit `probe_still_bypasses_the_query_cache`; unit `disabled_cache_has_no_lookups` | Open |
| SPEC-0002-R45 | When a session is started with metadata filters, the engine shall apply them exactly as R21–R23 define (pushdown where supported, a `FilterReport` on every emission, fail-closed `MetadataUnavailable`) in interactive mode as well as evaluation mode, with the interactive depth kept at the 1..=50 clamp; `Engine::search_with` shall keep the v1.1 rule that rejects interactive filters. | integration `interactive_session_applies_filters`; unit `interactive_session_filter_metadata_failure_is_typed`; unit `search_with_still_rejects_interactive_filters` | Open |
| SPEC-0002-R46 | The shell shall expose `start_search(query, limit, filters, channel)`, `cancel_search(session_id)`, and `get_capabilities`; each command body shall be one engine call plus argument mapping and, for `start_search`, the §4.4-declared forwarding loop that sends every update in order on the channel and stops on `Finished`; the shell shall start each interactive search with `Supersession::CancelActiveInteractive` (so the engine, not the shell, supersedes the previous query), keep a registry of the active session, discard an update whose session id is not the active one, and contain no ranking, filtering, or snippet logic; the webview capability set shall not change. | inspection of `apps/desktop/src-tauri`; shell unit `forwarder_sends_every_update_in_order`; shell unit `forwarder_stops_on_finished`; shell unit `stale_session_updates_are_discarded` (component tests from WP-7.8; inspection until then) | Implemented (WP-4.3) |
| SPEC-0002-R47 | The engine shall emit one `tracing` span per session and per executed stage carrying only counts, durations, emission names, and ids, never content, query text, or a path; it shall install no subscriber and persist no span or update. | unit `session_spans_are_one_per_stage_and_privacy_safe` (capturing subscriber); inspection `engine_installs_no_subscriber` | Open |
| SPEC-0002-R48 | When `Engine::shutdown` is called, the engine shall cancel every active session, deliver no update after shutdown begins, and wait for the session workers for up to SPEC-0007's scheduler shutdown budget (`indexing.shutdown_budget_ms`, default 2,000 ms); it shall record a terminal outcome for every session before returning — `Cancelled` when the worker retires within the budget, or `Failed { error: SessionError::ShutdownTimeout }` when a worker is still inside a non-preemptible model call at the deadline. The watcher and worker join of R14 shares the same deadline (v0.19, ADR-0099); a timed-out session worker is abandoned with its typed outcome, and the process then exits. | integration `shutdown_cancels_active_sessions`; unit `no_update_after_shutdown_begins`; unit `shutdown_joins_session_workers_within_the_budget`; unit `shutdown_timeout_is_a_typed_failure` (fake blocking model); existing `shutdown_stops_watchers` | Open |
| SPEC-0002-R49 | The engine shall publish the `IndexControl` surface of SPEC-0007 §4.5 verbatim as `Engine::index_control`, without redefining its scope, events, errors, or behavior, and without exposing it as a v2 search payload; `reindex(scope)` and `subscribe` semantics stay SPEC-0007's. | unit `index_control_surface_is_published_verbatim` (compile-time); inspection of the §4.5 signatures; existing SPEC-0007 tests | Open |

Dependency map for the consuming specs and phases:

| Consumer | v2 capability |
|---|---|
| SPEC-0013-R31 | R40, R46: `ProvisionCapabilities` on every update and `Engine::capabilities` |
| SPEC-0011-R31 | R39: the structured snippet payload |
| SPEC-0007 §4.5 | R49: `IndexControl` published on `Engine` |
| WP-7.3 (SPEC-0014 v2) | R26–R35, R46: start/next/cancel, stable identity, stale-generation discard |
| WP-7.5 | R45: interactive filters on the session path |
| WP-7.7 | R39: highlights, flags, and locator without parsing text |
| WP-4.1/WP-4.4/WP-4.8 | R43: a `RankingConfig` per run without a restart |
| SPEC-0003 §3.2 | R28, R32, R38: per-emission timings, cancellation, determinism for S1–S4/S6 rows |

> **Amendment to R25 (declared and narrow).** R25's "every v1/v1.1 JSON payload
> shape" continues to freeze every search-result, status, and command payload.
> `SearchTelemetry` (schema 2 with the extended stage/delivery sets) and
> `EngineConfigSnapshot` (schema 2 with `ranking`) are the declared v2 forms of
> those two **versioned diagnostics**, and `EngineError` gains `SearchBusy`;
> §4.4 gains one declared transport exception. Nothing else in R25 changes. The
> v1.1 tests named in R41 prove the two bumps, and the in-repo consumers are
> updated in the same WP.

### 10.4 Interfaces

#### 10.4.1 Session types (v2 types in `seeky-core`, re-exported by `seeky-engine`; the API v2.1 `SessionMessage`, `SessionFailure`, and `SessionFailureCause` are in `seeky-engine`, re-exported to the shell)

`SearchRequest`, `SearchOptions`, `SearchMode`, `MetadataFilter`, `DepthReport`,
`FilterReport`, `SearchResponse`, `SearchHit`, `SearchTelemetry`,
`QueryEmbeddingTiming`, `StageEvent`, `RankingEvent`, `Emission`, `Locator`,
`Highlight`, `SnippetStrategy`, and `ProvisionCapabilities` are reused
unchanged. The following are new.

`start_search`'s channel carries `SessionMessage` (API v2.1, D-0103): the v1
updates, or exactly one terminal failure after the updates the session kept.

```rust
/// What start_search's channel carries. Untagged: an Update's wire bytes are
/// the v1 SearchUpdate bytes, so no client sees a new shape for a success.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum SessionMessage {
    Update(Box<SearchUpdate>),
    Failed(SessionFailure),
}

/// Category only: never error text, a path, or document content.
#[derive(Clone, Debug, Serialize)]
pub struct SessionFailure {
    pub session_id: SessionId,
    pub cause: SessionFailureCause, // store | generation_unavailable | shutdown_timeout | ranking | internal
}

/// Serialized snake_case; exactly these five values.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionFailureCause {
    Store,
    GenerationUnavailable,
    ShutdownTimeout,
    Ranking,
    Internal,
}
```

```rust
/// Process-local, opaque, monotonic. Never derived from content or user data.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize)]
#[serde(transparent)]
pub struct SessionId(pub u64);

/// Per-session options. `search` is the v1.1 request options, unchanged.
#[derive(Clone, Debug, Default)]
pub struct SearchSessionOptions {
    pub search: SearchOptions,             // mode, filters, telemetry
    pub supersession: Supersession,        // default None
    /// Only lowers the configured stage budget; never raises it.
    pub stop_after: Option<Emission>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Supersession {
    #[default]
    None,                    // sessions are independent (bench, tests)
    CancelActiveInteractive, // the desktop's new-query behavior
}

/// One emission: the complete ordered list, its diagnostics, and its flags.
#[derive(Clone, Debug, Serialize)]
pub struct SearchUpdate {
    pub session_id: SessionId,
    pub stage: Emission,                   // Instant | Hybrid | Refined | Reranked
    pub sequence: u32,                     // 0-based, strictly increasing
    pub is_final: bool,                    // true exactly on the last update
    pub response: SearchResponse,          // §4.1 shape, full list of this emission
    pub snippets: Vec<HitSnippet>,         // one per hit with a snippet; see R80
    pub events: Vec<RankingEvent>,         // stages of this emission + degraded signals
    pub depth: DepthReport,
    pub filter: Option<FilterReport>,
    pub telemetry: Option<SearchTelemetry>, // Some only when options.telemetry
    pub capabilities: ProvisionCapabilities, // SPEC-0013 §4.4, unchanged
    pub elapsed_ns: u64,                   // session start -> this update, monotonic
    pub config_version: u32,               // RankingConfig.version the session used
    pub config_hash: String,               // RankingConfig::sha256() for the session
}

/// The structured snippet of one hit; the text is `response.hits[i].snippet`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct HitSnippet {
    pub hit_index: usize,        // index into SearchUpdate.response.hits
    pub start_utf8: u32,         // SPEC-0011 Snippet.start_utf8
    pub end_utf8: u32,           // SPEC-0011 Snippet.end_utf8
    pub highlights: Vec<Highlight>, // byte ranges into the hit's snippet text
    pub leading_truncated: bool,
    pub trailing_truncated: bool,
    pub locator: Locator,
    pub strategy: SnippetStrategy,
}

/// Engine-level query-embedding cache settings; not a ranking knob.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueryCacheConfig {
    pub enabled: bool,  // default true
    pub capacity: usize, // default 256 entries; 1..=4096 when enabled
}

impl Default for QueryCacheConfig {
    fn default() -> Self { Self { enabled: true, capacity: 256 } }
}
```

Every update has its `snippets` (R80). The update also carries `typed_filters` (R77),
`meaning` (R78), and `words`, `why`, and `no_word` (R79). `no_word` is in the final update only (ADR-0111).

`Emission` is SPEC-0010's type, so the four names have one definition.
`SearchUpdate.stage` serializes as `instant`, `hybrid`, `refined`, or
`reranked`. `response.took_ms` is the cumulative session elapsed time floored to
milliseconds, matching the v1 field's meaning; `elapsed_ns` is the authoritative
clock for the benchmark gates. `HitSnippet.start_utf8`/`end_utf8` are offsets
into the canonical document text; `highlights` are offsets into the hit's
snippet string (SPEC-0011-R32). `SearchUpdate` is the wire payload and lives in
`seeky-core`; the handle and outcome types of §10.4.2 and the error of §10.4.3
live in `seeky-engine` because they reference `seeky-search`'s `RankingError`.

#### 10.4.2 Engine methods

```rust
impl Engine {
    // v1 and v1.1 signatures and behavior, unchanged.
    pub fn search(&self, request: &SearchRequest) -> Result<SearchResponse, EngineError>;
    pub fn search_with(&self, request: &SearchRequest, options: &SearchOptions)
        -> Result<SearchOutcome, EngineError>;
    pub fn probe_query_embedding(&self, text: &str) -> Result<QueryEmbeddingProbe, EngineError>;
    pub fn config_snapshot(&self) -> Result<EngineConfigSnapshot, EngineError>;

    // v2 progressive surface.
    pub fn start_search(&self, request: &SearchRequest, options: &SearchSessionOptions)
        -> Result<SearchSession, EngineError>;

    // v2 configuration and capability surface.
    pub fn ranking_config(&self) -> RankingConfig;
    pub fn set_ranking_config(&self, config: RankingConfig) -> Result<(), EngineError>;
    pub fn query_cache_config(&self) -> QueryCacheConfig;
    pub fn set_query_cache(&self, config: QueryCacheConfig) -> Result<(), EngineError>;
    pub fn clear_query_cache(&self);
    pub fn capabilities(&self) -> ProvisionCapabilities;
    pub fn index_control(&self) -> IndexControl; // SPEC-0007 §4.5, verbatim
}

/// One handle per session. Not `Clone`; share it as `Arc<SearchSession>`.
pub struct SearchSession { /* id + Arc<Inner> */ }

impl SearchSession {
    pub fn id(&self) -> SessionId;
    /// Blocking receive; `Finished` repeats on every poll after the last update.
    pub fn next(&self) -> SearchPoll;
    /// Bounded receive; `Timeout` is not a state change.
    pub fn next_timeout(&self, timeout: Duration) -> SearchPoll;
    /// Non-blocking, idempotent; true when it transitioned to cancelled.
    pub fn cancel(&self) -> bool;
}

impl Drop for SearchSession { /* cancels unless already terminal */ }

/// Terminally, exactly once, after the last update.
#[derive(Debug)]
pub enum SessionOutcome {
    Completed { last_stage: Emission, emissions: u32, total_ns: u64 },
    Cancelled { last_stage: Option<Emission>, emissions: u32, total_ns: u64 },
    Superseded { by: SessionId, last_stage: Option<Emission>, emissions: u32 },
    Failed { last_stage: Option<Emission>, emissions: u32, error: SessionError },
}

#[derive(Debug)]
pub enum SearchPoll {
    Update(SearchUpdate),
    Timeout,                          // only from next_timeout
    Finished(Arc<SessionOutcome>),    // repeatable, never followed by Update
}
```

The handle is deliberately **not** `Clone`: one session has one handle, shared as
`Arc<SearchSession>` where a second owner is needed (the shell's forwarder and
its cancel command). Dropping the last owner cancels the session, so a shell
that loses its registry entry cannot leak a worker. `Arc<SearchSession>` is
`Send + Sync` because the handle is. The outcome is not `Clone` either; the
handle stores it once and returns the same `Arc<SessionOutcome>` on every later
call, so `Finished` is repeatable without copying an error.

`start_search` returns as soon as the session is admitted and validated; the
pipeline runs on the session's worker. A caller that wants one blocking answer calls
`search`/`search_with`, which run the same pipeline (R69), keep their v1/v1.1 limits,
errors, and filter rules, and never create a session. `start_search` validates a filter with R21–R23 in either mode and does
**not** copy the v1.1 rule that rejects filters with `SearchMode::Interactive`;
that rule stays specific to `search_with` (R45). `SearchOptions` gains no field:
only its `filters` doc comment is reworded to say "valid only with Evaluation
for `search_with`".

`EngineError` gains exactly one additive variant, for admission only:

```rust
#[error("search busy")] SearchBusy,
```

No existing `EngineError` variant, condition, or message changes, and
`SearchBusy` is returned only by `start_search`; `SessionError` is not an
`EngineError`. `EngineError` is not `#[non_exhaustive]`, so a v1 consumer with
an exhaustive match must add the variant; the in-repo consumers are updated in
the same WP (a declared v1 change, R41 and §10.5.9).

#### 10.4.3 Session error (in `seeky-engine`)

```rust
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("store error: {component:?}")] Store { component: StoreComponent },
    #[error("generation unavailable")]     GenerationUnavailable,
    #[error("shutdown timeout")]           ShutdownTimeout,
    #[error("ranking error: {0}")]         Ranking(#[from] seeky_search::RankingError),
    #[error("internal error: {0}")]        Internal(&'static str),
}
```

`Cancelled` and `Superseded` are outcomes, not errors. `ShutdownTimeout` is the
one terminal error that can arrive during shutdown (R48). Every variant is
path-, content-, and query-free. A `RankingError::Cancelled` is mapped to the
session's `Cancelled` outcome, never to `Failed`.

#### 10.4.4 Telemetry vocabulary

`DeliveryStage` (§9.4.5) gains the four emission variants; `Single` remains for
`search_with`:

```rust
pub enum DeliveryStage { Single, Instant, Hybrid, Refined, Reranked }
```

`SearchTelemetry.schema_version` becomes `2`. `SearchStage` gains the finer
slots SPEC-0010 §7 Q3 asks for, in this canonical order:

```rust
pub enum SearchStage {
    Filename, Lexical, Dense, Fuse,       // v1.1 values and order
    Hydrate,                              // new: fused-pool hydration (v0.13, S3.2)
    Document, Dedupe,                     // new: document layer slots
    Rerank, Reaggregate, Snippets,
}
```

A v2 update's `telemetry` covers only the stages executed in that emission, at
most once each, in that order; `total_ns` is cumulative from session start.
Only `Hydrate`, `Document`, `Dedupe`, `Rerank`, and `Reaggregate` are new
(`Length` and `Diversify` were here until v0.28); the five v1.1 values stay. `Hydrate` sits between `Fuse`
and `Document` because the fused pool is what is hydrated, and it is emitted
only by a phase that hydrates, so `search_with` never reports it. Both bumps are **declared v1.1 changes**
(R41): `search_with` still reports `delivery_stage = single`, but its telemetry
is `schema_version = 2` with the extended stage vocabulary, and every exhaustive
match in an in-repo consumer is updated in WP-4.3. No hit, score, order, filter,
or error changes.

#### 10.4.5 Shell commands

| Command | Engine call | Change from v1 |
|---|---|---|
| `start_search(query, limit, filters, channel)` | `start_search` with `Supersession::CancelActiveInteractive` and the optional `MetadataFilter`, then a forwarder loop over `next_timeout` on a blocking thread that sends each update, and at most one terminal failure message, on the channel | new |
| `cancel_search(session_id)` | `SearchSession::cancel` from the shell's registry | new |
| `get_capabilities` | `capabilities` | new |
| `search_documents(query, limit)` | `search` | unchanged; kept until WP-7.3 migrates the UI |

Each body is a call plus error mapping and, for `start_search`, the forwarding
loop that is the single declared §4.4 v2 transport exception; it only moves
messages and never inspects or ranks them. The channel is
`tauri::ipc::Channel<SessionMessage>` (architecture §6; API v2.1 adds the
`Failed` variant, sent exactly once for the active session when it terminates
as `Failed`, with a category-only payload); the shell never touches the
engine's worker or store.

#### 10.4.6 Configuration snapshot v2

`EngineConfigSnapshot` renders exactly this document (key order is canonical
JSON, so alphabetical at the top level). Values are illustrative of the current
build, not new defaults; `/* … */` marks content elided from this example and is
not a schema element. Every other key, type, and order is normative.

```json
{
  "execution": {"inter_op_threads": 1, "intra_op_threads": 1,
                "provider": "cpu", "query_batch": 1},
  "models": [],
  "ranking": {
    "config": { /* the complete RankingConfig canonical document, SPEC-0010 §4.2 */ },
    "sha256": "<64 lowercase hex of ranking.config's canonical bytes>",
    "version": 2
  },
  "schema_version": 2,
  "search": {
    "default_limit": 20,
    "delivery": {"emissions": ["instant", "hybrid", "refined", "reranked"],
                 "max_active_sessions": 4},
    "evaluation_max_hits": 1000,
    "filters": {"metadata_fields": ["extension", "modified", "folder", "size"],
                "post_fallback": true,
                "pushdown": ["extension", "modified", "folder", "size"]},
    "interactive_max_hits": 50,
    "query_cache": {"capacity": 256, "enabled": true}
  }
}
```

The `ranking.config` object is exactly `RankingConfig::canonical_json()` parsed
back, so `ranking.sha256 == RankingConfig::sha256()`. The former illustrative
`search.candidate_depths`, `search.fusion`, `search.document`,
`search.rerank`, `search.diversity`, and `search.snippets` keys are removed:
the ranking document is the single source. `snippets` and every other ranking
or snippet knob appear only under `ranking.config`. An active model adds one
entry per model exactly as §9.5.7 defines, including a reranker or snippet
scorer. This is a **declared v1.1 snapshot change** (R41): `config_snapshot`
returns schema 2, every v1.1 baseline `config_hash` changes once, and the
`--allow-config-change`/new-baseline path of §10.5.7 covers the transition.

### 10.5 Behavior details

#### 10.5.1 Session state machine

```text
start_search(valid) ──> Running ──update*──> Completed
      │                   │  │
      │                   │  ├─cancel()────> Cancelled
      │                   │  ├─supersede()─> Superseded
      │                   │  └─error───────> Failed
      └─invalid──────────> (no session, typed EngineError)
```

- `start_search` validates first (mode limits, filter validity and root
  existence, `stop_after`), then admits and spawns the worker; the session is
  `Running` when `start_search` returns, and the first `next` can yield any
  update or the terminal outcome. A validation failure cancels nothing (R27).
- The worker executes the SPEC-0010 §5.1 pipeline and pushes one update per
  emission. It polls the token before each stage and before each micro-batch.
- `cancel` is a single atomic store plus a queue drain; it never waits for the
  worker, the store, or a model (R32).
- The terminal outcome is created once and cached; every poll after the last
  update returns `Finished` with the same outcome (R28).
  Dropping the last handle cancels a session that has not yet finished.
- A stage panic is caught at the worker boundary, mapped to
  `Failed(Internal("stage panic"))`, and never unwinds across the session
  (R35).

#### 10.5.2 Emissions, budgets, and no duplicate stages

- The emission set and each emission's stages are exactly SPEC-0010 §5.1:

  ```text
  Instant:   analyze → retrieve(filename ∥ lexical) → document(group) → snippets
  Hybrid:    retrieve(dense) → fuse → document(group, passage-dedupe, aggregate,
                                              exact+near collapse) → snippets
  Refined:   snippets
  Reranked:  rerank → reaggregate
  ```

  From step S6.2 of plan `2026-12-25-search-ranking` on (R82), this is the order of the reports. The embedding and the search by
  meaning run while the stages of `Instant` run, and are reported with `Hybrid`.

- `Instant` is always delivered, even with zero hits: it tells the caller that
  filename/lexical work is done and that later stages may still add results.
- The stage budget of the query class (SPEC-0010-R19) and
  `SearchSessionOptions.stop_after` both only cut the pass short; the lower of
  the two wins, and a caller can never raise the budget. `stop_after = Instant`
  is the "quick look" mode of the shell.
- The `Reranked` emission exists only when the budget allows reranking, the
  reranker is enabled, a model is active, the 10-pair floor is met, and the
  pass was not skipped by class, margin, or time. The absence is reported in
  `events` (a `Degraded` or a `Rerank` stage event with its switch), never
  fabricated, and the caller must not assume it arrives.
- The reranked pass never blocks or delays `Refined`: `Refined` is delivered
  first, and the reranked ordering replaces it later as the next update, as
  ADR-0027 decision 1 requires. Because R29 keeps document and passage ids
  stable across emissions, the shell can reorder in place without moving the
  item under the pointer or keyboard focus (WP-7.3 owns the rendering).
- `is_final` marks the last update the session will deliver, whether it is
  `Refined` or `Reranked`. `Finished` follows it.
- A stage that is disabled by config still appears in `events` with
  `StageSwitch::DisabledByConfig` when §5.1 assigns it to the emission; it is
  not silently missing. Stages are never reported twice in one emission, and
  across emissions only the stages §5.1 names twice may repeat — `Retrieve`
  (filename/lexical in `Instant`, dense in `Hybrid`), `Document` (`Instant`,
  `Hybrid`), and `Snippets` (`Instant`,
  `Hybrid`, `Refined`); no other stage repeats (R30). Every entry in `events`
  carries the update's own `emission`, so an event can never describe another
  emission than the list it accompanies.

#### 10.5.3 Delivery, backpressure, and locking

- The hand-off is a bounded channel of capacity two per session; `next` and
  `next_timeout` pace the worker. Updates are never coalesced and never dropped
  except by cancellation; each carries the full list, so coalescing would be
  safe but is not allowed, because the UI's stage-by-stage narrative depends on
  every emission.
- A full queue blocks the worker at the send point **after** it has dropped the
  store read snapshot and every lock. The worker therefore stalls only itself:
  indexing, the writer, other sessions, and the shell stay live (R31). A test
  performs a store write while a consumer is stalled.
- A session is one worker thread. Admission is at most four visible sessions and
  at most eight live workers (visible plus cancelled-but-retiring); beyond
  either, `start_search` returns `SearchBusy` (R34). A cancelled worker releases
  its visible slot at once and its thread at the next boundary, or when an
  in-flight model call returns; rapid typing therefore cannot create unbounded
  threads, though a retiring call can still occupy the inference pool and delay
  the next session's model stage (reported by S2). From step S6.4 on (R83), a superseded worker does not count
  for the eight. It starts no further statement or model call, so it ends with what it is doing: its statement or
  scan within S4, a model call when that returns.
- No store read snapshot, index lock, writer lock, or inference lock is held
  across an inference call or across a blocked delivery. A stage that needs
  both hydration and a model hydrates first, releases the snapshot, then
  infers; the session never re-opens a different generation mid-flight.
- A session pins one index generation for its whole life: promotion of a new
  generation does not change a running session, and a generation is not removed
  while a session holds it (SPEC-0006 §5). The blocking path's behavior is
  unchanged.
- `next_timeout` never drives correctness; it exists so a shell forwarder can
  poll cancellation and so tests can assert a bounded wait. `Timeout` is not a
  state change and may be repeated.

#### 10.5.4 Cancellation and supersession

- `cancel` sets the token, drains the queue, and publishes
  `Finished(SessionOutcome::Cancelled { .. })` itself. After it returns, no
  `Update` is delivered (R32). The worker observes the token at every stage
  boundary and before every reranker or snippet micro-batch; it discards partial
  output and exits.
- A single ONNX `run` is not preemptible. The observable session is terminal
  immediately; the worker's retirement is bounded by the current model call,
  not by S4. §10.6.2 reports retirement separately and §10.7 Q1 records the
  definition; shutdown waits for it up to the SPEC-0007 budget and otherwise
  records `ShutdownTimeout` (R48).
- From step S6.4 on (R83), the token is also asked inside SQLite and inside the scan of the vectors
  (SPEC-0006-R78), and a superseded worker does not count for `SearchBusy`.
- Supersession is opt-in (`Supersession::CancelActiveInteractive`) and applies
  only to interactive sessions. "Active" means admitted, interactive, and not
  yet terminal; a cancelled-but-retiring worker is not active. It is the
  desktop's behavior: when a new query arrives, the previous session is
  cancelled after validation, terminates `Superseded { by: new_id }`, and
  executes no further stage. Evaluation sessions are never superseded, so a
  bench run cannot be truncated by a concurrent query (R33).
- Because updates are drained, a superseded session's queued lists never reach
  the caller; the shell additionally compares `session_id` with its active id
  before forwarding, so a racing update already in the channel is discarded
  (R46).

#### 10.5.5 Fail-open, typed failure, determinism

- Optional stage failures are degradations, not session failures: a missing
  semantic capability, a dense-embedding error, a reranker error, an overrun,
  or a snippet-scorer error keeps the previous ordering, reports the cause in
  `events` (and, when the cause is a missing capability, in `capabilities`), and
  lets the session complete (R35). This is
  v1's embedding-failure behavior, generalized to every optional stage and
  aligned with SPEC-0010-R48/R12 and SPEC-0011-R26.
- Required failures terminate `Failed`: a store read, an index contract
  violation, an unavailable generation, non-finite scores, malformed index
  data, or a stage panic. Earlier updates stay valid; the shell keeps the last
  list. The engine remains usable and the store is not poisoned.
- Empty results are a successful emission. A query with no matches at Instant
  may still gain results at Hybrid; the caller must not treat an empty Instant
  as "no results" (the `is_final` flag is the only terminal signal).
- Scores are the frozen v1 score scale, normalized over the list of their own
  emission (`build_hits`'s divide-by-max; a list holding a zero or negative
  score, such as cross-encoder logits, is min-max normalized instead, so the
  best hit is always 1.0 and every score lies in [0, 1], D-0195). A hit's
  score can therefore change
  between emissions as the list and its maximum change; the *ordering* is what
  the caller consumes, and only the final emission's scores are comparable with
  the blocking pass (R37). The shell sorts by the server order, never by a score
  it recomputes.
- Determinism is per SPEC-0010-R7: for a fixed generation, config, query,
  filter, and fixed component outcomes, the emission count and every hit list,
  score, order, event list, and stage name are identical across runs and
  processes. Timing-driven skips (`RerankOutcome::Skipped { Budget }`,
  adaptive reduction) may change the ordering and are always reported.
- The session never produces a second ranking implementation: it orchestrates
  the same `seeky-search` stages as the blocking pass, and the final emission is
  the blocking pass's output (R37). `search`, `search_with`, and `search_ranked`
  are that blocking pass (R69).

#### 10.5.6 Query-embedding LRU

- One cache per engine, process-local, in memory only; never persisted, logged,
  or sent anywhere. Its capacity is `QueryCacheConfig.capacity`; it is an LRU.
  `set_query_cache` accepts `capacity` in `1..=4096` when enabled (a disabled
  cache ignores the capacity) and otherwise returns `InvalidInput`.
- Key: the active vector-space identity (`ActiveModelDescriptor` space key plus
  model content hash and deployed variant) and a SHA-256 digest of the exact
  query bytes. The plaintext query is not retained by the cache; the vector is
  the value.
- A hit must not change any hit, score, order, filter outcome, or error; it
  only replaces the embedding call. Telemetry reports `cache_hit = true`; a
  miss and an unavailable model report `false`.
- The cache is cleared on a model, space, or cache-configuration change and on
  `clear_query_cache`. `probe_query_embedding` (R20) stays uncached and does
  not populate it. A disabled cache does no lookup and no insert.
- The cache is not part of `RankingConfig`: it changes latency and memory, not
  ranking. Changing its configuration changes the snapshot, not the ranking
  hash.
- Memory bound: `capacity × dimension × 4` bytes plus keys; at the initial
  256 × 384 it is under 0.5 MB. The WP-4.3 report records the measured RSS and
  hit rate; the value is owned by this spec until a measurement replaces it.

#### 10.5.7 Configuration snapshot and hash migration

- `schema_version` is 2 for every engine built from this spec. The v1.1
  snapshot shape is not emitted by the same build; this is the declared v1.1
  diagnostics change of R41, not a v1 search change.
- `ranking.config`, `ranking.version`, and `ranking.sha256` are the only place
  ranking and snippet knobs appear; the duplicated illustrative keys of §9.5.7
  are removed. `ranking.sha256` equals `RankingConfig::sha256()`.
- The snapshot's own `sha256()` remains the lowercase SHA-256 of the canonical
  bytes and remains a **component** of the harness `config_hash` (SPEC-0003
  R16, §9.5.7); the ranking hash is a second component, not a replacement.
- Every v2 snapshot hash differs from every v1 snapshot hash, because
  `schema_version`, the `ranking` object, and the `search` shape changed. No
  baseline is compared across the bump: a v2 run starts a new baseline, the
  harness records the schema version, and `--allow-config-change` (or a new
  baseline report) covers the transition. Within schema 2 the snapshot is
  stable for equal effective configurations and path-independent.
- The effective values come from the engine's current `RankingConfig`,
  `QueryCacheConfig`, and the session limits, never from re-derived defaults or
  the query. An invalid `RankingConfig` cannot be set, so it cannot reach the
  snapshot (R43).
- `search.delivery.emissions` lists the emissions this build can deliver, in
  order; a build without a reranker model still lists `reranked` because the
  capability is code-level, and the emission's absence at runtime is reported
  in the update events (R28, R40). Consumers use it as a vocabulary, not as a
  promise per query.

#### 10.5.8 Privacy and observability

- "Telemetry" remains in-process diagnostic data returned to the caller
  (§9.4.5): nothing is collected, persisted, logged, or sent over a network
  (P3, ADR-0010).
- Session metadata — ids, `events`, `telemetry`, `SessionOutcome`,
  `SessionError`, spans, trace fields, and the config hash — carries counts,
  durations, stage and emission names, typed reasons, and hashes only. It never
  carries query text or a query digest, document or passage text, titles, file
  names, paths, or user identity (R36). The query digest exists only inside the
  process-local cache as a key.
- The result payload legitimately carries the v1 hit fields, including title,
  path, extension, and snippet, because that is the v1 contract the shell
  already renders; v2 adds no field to a hit and no content to an event.
- Spans: one `search.session` span per session and one span per executed stage
  (`search.instant`, `search.hybrid`, `search.refined`, `search.reranked`, and
  the stage names of §5.3), with counts, durations, emission, and session id
  only. The engine installs no subscriber.
- Shutdown cancels every session and no update is delivered after it begins
  (R48). The engine waits up to SPEC-0007's `indexing.shutdown_budget_ms`
  (default 2,000 ms) for the session workers; a worker inside a single
  non-preemptible model `run` may outlive that budget, in which case its
  session is already terminal as `Failed { error: SessionError::ShutdownTimeout }`
  and the process exits with the thread unwinding. The watcher and worker join
  of R14 shares that deadline (v0.19, ADR-0099).

#### 10.5.9 v1 compatibility and migration rules

1. **No v1/v1.1 search-result or command change.** `Engine::search` and
   `Engine::search_with` keep their hits, scores, order, filter outcomes, and
   errors; `SearchRequest`, `SearchOptions` (no new field), `SearchResponse`,
   `SearchHit`, `EngineStatus`, `EngineConfig`, `EngineEvents`, and the §4.4
   payloads keep their v1 shapes, with the single §4.4 transport exception
   below. The v1.1 search-result and command schemas are frozen, except the
   optional fields of R71 to R73 (v0.22), which are absent unless they apply.
2. **Additive surface plus declared v1.1 bumps.** v2 adds the §10.4 types, the
   §10.4.2 methods and handle, and three shell commands, and declares three
   public v1.1 changes: `SearchTelemetry` schema 2 with the extended
   `SearchStage`/`DeliveryStage` sets (§10.4.4), `EngineConfigSnapshot` schema 2
   (§10.4.6), and `EngineError::SearchBusy` (§10.4.2). None of those enums is
   `#[non_exhaustive]`, so an exhaustive v1.1 match must add the variant; the
   in-repo consumers are updated in the same WP. The `start_search` forwarding
   loop is the one declared §4.4 transport exception; no existing condition
   changes.
3. **Payload reuse, not replacement.** Every update embeds the v1
   `SearchResponse`, so the UI's hit rendering and the bench's parsing keep
   working; `SearchHit` is unchanged.
4. **Blocking paths stay.** `search`/`search_with` keep their v1/v1.1 signatures,
   the interactive 1..=50 clamp, the evaluation rules, and the rejection of
   interactive filters in `search_with` (R45); their order is that of a session
   (R69, v0.20). `seeky-bench` drains a session (SPEC-0003-R41); `search_with` still reports `delivery_stage = single`, with
   `schema_version = 2` and the extended stage vocabulary, which a consumer
   must read as a versioned schema (proposed to SPEC-0003 as a run-record
   field).
5. **Golden snapshots.** v2 itself needed no re-capture; v0.20 captured them once
   more from the pipeline of the application (§5.5). v2 changes no extraction, chunking, tokenizer, or
   embedding input.
6. **Config hashes change once, declared.** `EngineConfigSnapshot.schema_version`
   1 → 2 invalidates every prior `config_hash` by design; this is the declared
   v1.1 diagnostics change of R41, not a v1 search change. Baselines are not
   compared across the bump (SPEC-0010-R4, SPEC-0003 R16/R31); within schema 2
   the snapshot is stable. `RankingConfig.version` stays 2 because v2 adds no
   ranking knob and changes no ranking default.
7. **Shell migration is staged.** The v1 `search_documents` command stays until
   WP-7.3 switches the search view to `start_search`; both may coexist in one
   release. WP-7.4/WP-7.6 may add `get_capabilities` earlier without touching
   search.
8. **No search-result flag day.** A caller that never calls `start_search` sees
   the same hits, scores, order, filters, errors, and command payloads. What
   changes is declared and versioned: the telemetry and snapshot schemas bump
   once, `EngineError` gains `SearchBusy`, and §4.4 gains the `start_search`
   transport exception. A v1.1 consumer that reads those diagnostics must
   accept the schema bump and start a new baseline.

### 10.6 Acceptance

#### 10.6.1 Tests to write first

Write these before the implementation, hardware-free unless marked, with the
requirement ID in the name or a doc comment. Use temporary directories, fixed
fixtures, fake models for component failures, and no network.

| Test | Requirement IDs |
|---|---|
| `session_is_send_sync` | R26 |
| `session_ids_are_opaque_and_monotonic` | R26 |
| `dropping_a_session_cancels_it` | R26 |
| `invalid_start_creates_no_session` | R27 |
| `invalid_start_does_not_cancel_active_session` | R27 |
| `supersession_happens_only_after_validation` | R27, R33 |
| `evaluation_session_rejects_supersession` | R27 |
| `instant_is_always_the_first_emission` | R28 |
| `emissions_follow_the_stage_budget` | R28 |
| `stop_after_only_lowers_the_budget` | R28 |
| `no_reranked_emission_without_a_reranker` | R28, R40 |
| `final_flag_marks_the_last_update` | R28 |
| `terminal_outcome_is_created_once_and_repeats` | R28 |
| `each_update_carries_the_full_list` | R29 |
| `hit_identity_is_stable_across_emissions` | R29 |
| `update_response_is_the_v1_shape` | R29, R41 |
| `stages_are_canonical_and_unique_per_emission` | R30 |
| `stage_repeats_only_where_spec_0010_names_them` (Retrieve ×2, Document ×2, Snippets ×3, no other) | R30 |
| `retrieve_repeats_in_instant_and_hybrid_only` | R30 |
| `document_repeats_in_instant_and_hybrid_only` | R30 |
| `event_emission_matches_the_update_stage` | R30 |
| `stage_events_match_spec_0010_order` | R30 |
| `stalled_consumer_does_not_block_the_writer` | R31 |
| `stalled_consumer_does_not_stall_another_session` | R31 |
| `handoff_buffer_is_bounded_to_two_updates` | R31 |
| `no_lock_is_held_across_delivery_or_inference` | R31 |
| `cancel_is_non_blocking_and_idempotent` | R32 |
| `no_update_after_cancel_returns` | R32 |
| `cancel_discards_queued_updates` | R32 |
| `cancel_is_polled_at_every_stage_boundary` | R32 |
| `cancel_does_not_change_index_or_cache` | R32 |
| `new_interactive_query_supersedes_the_old_one` | R33 |
| `superseded_session_emits_nothing_after_the_new_start` | R33 |
| `supersession_does_not_affect_evaluation_sessions` | R33 |
| `at_most_one_interactive_session_is_active` | R33 |
| `fifth_concurrent_session_is_search_busy` | R34 |
| `live_worker_count_is_capped_at_eight` | R34 |
| `slot_is_released_after_finish` | R34 |
| `cancelled_sessions_retire_their_workers` | R34 |
| `optional_stage_failures_degrade_and_complete` | R35 |
| `required_failure_is_typed_and_keeps_earlier_updates` | R35 |
| `empty_results_are_a_successful_emission` | R35 |
| `stage_panic_terminates_without_poisoning_the_engine` | R35 |
| `session_metadata_contains_no_query_or_path` | R36 |
| `session_spans_and_errors_contain_no_sentinels` | R36 |
| `hit_fields_are_exactly_the_v1_set` | R36, R41 |
| `final_emission_equals_blocking_ranking_pass` | R37 |
| `final_emission_tie_order_is_total_and_stable` | R37 |
| `progressive_and_blocking_agree_with_a_fake_model` | R37 |
| `tier2_rerank_upgrade_reuses_refined_handoff_without_running_retrieval` | R61, R62 (v0.13, §12) |
| `two_sessions_are_identical` | R38 |
| `session_emissions_match_the_committed_fixture` | R38 |
| `timing_decisions_are_reported_not_implicit` | R38 |
| `snippet_details_align_one_to_one_with_hits` | R39 |
| `highlight_ranges_are_valid_into_the_hit_snippet` | R39 |
| `snippet_payload_adds_no_markup_or_duplicate_text` | R39 |
| `capability_flags_are_reported_on_every_stage` | R40 |
| `capabilities_equal_the_provisioner_value` | R40 |
| `no_fabricated_reranked_emission` | R40 |
| `v1_1_search_with_signature_is_unchanged` | R41 |
| `search_with_emits_telemetry_schema_2` | R41 |
| `search_with_telemetry_keeps_single_and_the_extended_stage_set` | R41 |
| `config_snapshot_reports_schema_2` | R41 |
| `config_snapshot_hash_is_stable_within_schema_2` | R41 |
| `search_busy_is_additive_and_only_from_start_search` | R41 |
| `search_options_has_no_new_fields` (inspection) | R41 |
| `v1_search_results_and_payload_are_unchanged` | R41 |
| Existing `golden_lexical`, `golden_hybrid_cpu` (`hw-tests`) | R41 |
| `config_snapshot_v2_shape_is_normative` | R42 |
| `config_snapshot_v2_is_path_independent_and_stable` | R42 |
| `config_snapshot_v2_changes_with_ranking_or_snippet` | R42 |
| `config_snapshot_v2_has_no_duplicate_ranking_keys` | R42 |
| `config_snapshot_v1_fixture_is_not_compared_across_the_bump` (inspection) | R42 |
| `set_ranking_config_applies_to_new_sessions_only` | R43 |
| `invalid_ranking_config_names_the_field_and_changes_nothing` | R43 |
| `updates_carry_the_session_config_hash` | R43 |
| `bench_can_run_two_configs_without_restart` | R43 |
| `query_cache_hit_does_not_change_results` | R44 |
| `query_cache_key_includes_the_space_identity` | R44 |
| `query_cache_retains_no_plaintext_query` | R44 |
| `query_cache_is_bounded_and_clearable` | R44 |
| `probe_still_bypasses_the_query_cache` | R44 |
| `disabled_cache_has_no_lookups` | R44 |
| `interactive_session_applies_filters` | R45 |
| `interactive_session_filter_metadata_failure_is_typed` | R45 |
| `search_with_still_rejects_interactive_filters` | R45, R41 |
| `forwarder_sends_every_update_in_order` | R46 |
| `failed_outcome_maps_to_one_terminal_message` | R46 |
| `forwarder_stops_on_finished` | R46 |
| `stale_session_updates_are_discarded` | R46 |
| `session_spans_are_one_per_stage_and_privacy_safe` | R47 |
| `engine_installs_no_subscriber` (inspection) | R47 |
| `shutdown_cancels_active_sessions` | R48 |
| `shutdown_joins_session_workers_within_the_budget` | R48 |
| `shutdown_timeout_is_a_typed_failure` | R48 |
| `no_update_after_shutdown_begins` | R48 |
| `index_control_surface_is_published_verbatim` | R49 |

Property tests (besides the examples above):

| Property | Requirement IDs |
|---|---|
| `emissions_never_regress_or_repeat` | R28, R30 |
| `emitted_hits_never_invent_a_document` (every emitted `doc_id`/`chunk_id` exists in the pinned generation) | R29, R37 |
| `cancel_at_any_boundary_terminates_within_s4` | R32 |
| `no_session_panics_on_malformed_index_data` | R35 |
| `session_metadata_is_content_free` (arbitrary sentinel queries and corpora) | R36 |

#### 10.6.2 Benchmark gates

| Gate | Measurement | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|---|
| S1 | `start_search` entry → `Instant` update, `elapsed_ns` p95 | `sdc-m`, dev | T1 CPU-only, warm | ≤ 30 ms | WP-4.3 report (pending) |
| S2 | entry → `Hybrid` update, p95 | `sdc-m`, dev | T1 | ≤ 120 ms | WP-4.3 report (pending) |
| S3 | entry → `Refined` update, p95 | `sdc-m`, dev | T1 | ≤ 400 ms | WP-4.3 report (pending) |
| S4 | `cancel()` call → terminal observation (`Finished`), p95 | 1,000 cancellations across stages | T1 | ≤ 5 ms | WP-4.3 report (pending) |
| S6 | entry → `Reranked` update, p95 | `sdc-m`, dev | T1 | ≤ 500 ms | WP-4.8/ADR-0027, amended by ADR-0081; v2 wires it |
| S5 | Hybrid p95 under indexing ÷ Hybrid p95 idle | `sdc-m`, dev | T1 | ≤ 1.5 | WP-4.3 report (pending) |

- Budgets are **cumulative from session start**, because the architecture's
  stages are inclusive ("Instant", "Hybrid +…"); a stage delta is reported but
  never used to claim a budget.
- A row is claimed only for a stage that actually emitted; an absent
  `Reranked` report is `not applicable`, never zero.
- From step S6.4 of plan `2026-12-25-search-ranking` on (R83), S4 has a second budget: `cancel()` or supersession → the
  worker has left SQLite and the scan of the vectors, p95 ≤ 5 ms. A model call is not part of it.
- **S4 secondary reading (reported, not a budget):** cancel → worker slot
  release, p95 per stage. It is bounded by the current model micro-batch, not
  by 5 ms; §10.7 Q1 records the definition to confirm.
- The test path is `start_search` → `next` → timestamp, with the engine's
  `elapsed_ns` as the authoritative clock; the harness never measures across
  threads with its own clock.
- Per-emission telemetry (`SearchTelemetry`, schema 2) supplies the stage rows
  to `seeky-bench`; `search_with` keeps supplying `Single` rows with the
  extended stage vocabulary.
- The schema-2 telemetry and snapshot transitions are declared changes, not
  budgets: a v2 run starts a new `config_hash` baseline, and no S1–S6 row is
  compared across the bump.
- No new quality gate: v2 changes no ranking, fusion, dedupe, rerank, diversity,
  snippet, extraction, or embedding behavior. Q1–Q7 and R3–R6 remain the
  ranking reports' (WP-4.12/B3). v2 must not regress them and has no quality
  claim of its own.
- Goldens: `golden_lexical` and `golden_hybrid_cpu` must pass against their baseline (R41, §5.5).

#### 10.6.3 Inspection

- `apps/desktop` calls only `start_search`, `cancel_search`,
  `get_capabilities`, `search`, and the existing commands; the forwarder
  contains no ranking, filtering, snippet, or path logic (R46).
- `SearchResponse`, `SearchHit`, `EngineStatus`, `SearchOptions`, and the §4.4
  payloads are unchanged, except the declared `start_search` transport
  exception (R41, R46); `cargo tree` shows no new dependency.
- The declared v1.1 bumps are the only v1.1 shape changes: `search_with` reports
  telemetry schema 2 with the extended stage set, `config_snapshot` reports
  schema 2, and `EngineError` has `SearchBusy`; the in-repo consumers compile
  with the new variants (R41, §10.5.9).
- The shutdown budget is SPEC-0007's `indexing.shutdown_budget_ms` (default
  2,000 ms) and a session worker that exceeds it has a typed
  `ShutdownTimeout` outcome (R48).
- No engine crate depends on `tauri`; no session type is defined in the shell
  crate (R41, SPEC-0001).
- No store read snapshot or lock is held across inference or delivery (§5.2,
  R31).
- `IndexControl` is exposed exactly as SPEC-0007 §4.5 defines (R49).
- Session metadata, spans, and errors contain no content, titles, query text,
  or paths (R36, R47); the engine installs no subscriber.

### 10.7 Risks and open questions

None blocks acceptance. Each row names the decider and the moment.

| # | Item | Proposal | Decides | Blocking |
|---|---|---|---|---|
| 1 | **S4's definition.** "Stale-query cancellation" can mean the caller stops seeing stale lists (observable terminal) or the worker stops computing (slot release). A single ONNX `run` is not preemptible, so the second reading cannot be ≤ 5 ms during query embedding (batch-1 p95 up to 20 ms per K1). | Gate S4 on the observable terminal, which is what the UI needs and what §10.5.4 guarantees; report worker retirement separately (§10.6.2). Record it in the decision log at acceptance. | Maintainer + acceptance reviewer | No |
| 2 | **Pull vs push transport.** The architecture sketches `SearchSink`/a Tauri channel; §10 chose a pull handle (`next`) because it is transport-agnostic, lets the consumer pace and cancel, and keeps the engine free of Tauri types. | Keep one primitive; the shell's `start_search` forwarder realizes the push shape. Do not add a second sink API. | Acceptance reviewer | No |
| 3 | **Session admission and limits.** Four visible sessions and one active interactive session are safety bounds, not measurements; the shell creates one at a time. | Keep the bounds; measure rapid-typing behavior in the WP-4.3 report and add a config key only if a measurement needs one. | WP-4.3 + orchestrator | No |
| 4 | **Query-cache defaults.** `enabled = true, capacity = 256` is an initial value with no quality effect; it costs < 0.5 MB at 384 dimensions and can hide a cold-cache S2 regression if the gate is measured on repeats. | Keep the defaults; gate S2 on a cold cache (unique queries or `clear_query_cache`), report hit rate and RSS, and let a later measurement change the capacity. | WP-4.3 report | No |
| 5 | **Snapshot size.** Embedding the full `RankingConfig` makes the snapshot a few kilobytes in every run record. | Keep the full document: a reproducible run needs the effective values, not only a hash, and the shape is path-free. Revisit only if run-record size becomes a problem. | Maintainer | No |
| 6 | **Four emissions vs ADR-0027's "Refined, then reranked".** The UI must not assume `Reranked` arrives, and a build without a reranker ends at `Refined`. | Keep the four names; `is_final` is the only terminal signal, and `search.delivery.emissions` is a vocabulary, not a per-query promise (§10.5.7). | SPEC-0014 author (WP-7.3) | No |
| 7 | **Snippet payload shape.** `HitSnippet` projects the `Snippet` without `text`; the text stays in `SearchHit.snippet`. | Keep the projection: it satisfies SPEC-0011-R31 and avoids sending every snippet twice; the shell indexes `hit_index` into the unchanged hit list. | SPEC-0011/SPEC-0014 authors | No |
| 8 | **Interactive filters.** R45 permits filters on the session path while `search_with` keeps the v1.1 rejection; WP-7.5 needs this, but it is a deliberate relaxation of R21's scope. | Keep it, scoped to sessions; record it in the decision log at acceptance. | Maintainer + acceptance reviewer | No |
| 9 | **Generation pinning.** A session pins one generation for its life; promotion must not change it and GC must not remove it. | Require the pin (§10.5.3); SPEC-0006's generation contract already keeps referenced generations alive. Confirm with the SPEC-0006 author. | SPEC-0006 author | No |
| 10 | **Telemetry and snapshot schema bumps.** v2 artifacts are not comparable with v1.1 artifacts. | Bump both, record the versions in the run record, and start a new baseline; propose the run-record fields to SPEC-0003. | SPEC-0003 author | No |
| 11 | **`SearchBusy` and the telemetry enums.** v2 adds one `EngineError` variant and new variants to the public `DeliveryStage` and `SearchStage` enums; none of the three is `#[non_exhaustive]`, so a v1.1 consumer with an exhaustive match must add them. The alternative — blocking admission — would break S4 under rapid typing. | Keep the additions and update the in-repo consumers in the same WP; declare the consumer impact in §10.5.9 item 2. | Acceptance reviewer | No |
| 12 | **`IndexControl` publication scope.** SPEC-0007 §4.5 asks SPEC-0002 v2 to publish it verbatim; a unified `Engine::subscribe` is still absent. | Publish `index_control` and leave a unified subscribe out (§10.2); the shell composes the index and provisioning streams. | SPEC-0007/SPEC-0014 authors | No |

**Cross-document conflict, for the record.** [architecture/overview.md](../architecture/overview.md)
§3 lists `Hybrid` as delivered "when semantic capability is active" and
`Refined` as including cross-encoder reranking. That sketch predates
[ADR-0027](../adr/0027-progressive-reranking-budget.md) decision 1 and
[SPEC-0010](SPEC-0010-ranking-pipeline.md) §5.1. v2 follows the higher-precedence
documents: four emissions, reranking only in `Reranked`, and a `Hybrid` emission
that still runs the score and the document layer when the dense channel is disabled
(its `Dense` stage reports `DisabledByConfig` and the capability is not ready).
The architecture document is the lower-precedence document; the orchestrator
should correct §3 and record the choice in the
[decision log](../archive/plans/decision-log.md). This spec's owned path cannot edit
either.

#### 10.5.10 Why a file has no text (R71)

The first row that fits holds. The left names of the second column are the typed
failure of the reading job (`JobErrorKind`), the right ones the outcome of
recognition (`OcrFileOutcome`).

| `no_text` | What indexing recorded |
|---|---|
| `picture_too_small` | `empty`, for a picture |
| `empty` | `empty`, for any other file |
| `recognition_failed` | `image_only`, and recognition `failed` |
| `no_text_found` | `image_only`, and recognition ended (`ocred`, `text_only`, or `partial_ocred` with an outcome for every page) without a passage |
| `not_recognized` | `image_only`, and no recognition yet, or one with the outcome `image_only` or `unavailable`, or `partial_ocred` with pages left |
| `password` | `encrypted` |
| `too_large` | `too_large`, `memory_limit`, `timeout` |
| `damaged` | `corrupt`, `panic` |
| `unsupported` | `unsupported`, `binary` |
| `not_read` | any other failure |
| absent | nothing |

## 11. Local search history (Accepted, WP-7.10)

> **Status: Accepted (delegated: llm:grok@2026-11-30, 2026-11-30, ADR-0029).** §1–§10 stay
> in force. This section adds R50–R60 only. It does not renumber R1–R49 and
> does not rewrite R36.
>
> **Clarification of R36 (not a rewrite).** R36's "no persistence of queries or
> results" remains true of a search session. `Engine::search`,
> `Engine::search_with`, and `Engine::start_search` write no history row, and
> a session still introduces no network call and no telemetry collection.
> Query persistence exists only through the history methods below, which store
> the submitted query and its filters and never a result.

### 11.1 Problem and goal

[ADR-0045](../adr/0045-local-search-history.md) and
[vision](../product/vision.md) §4 and §5.3 require a local log of searches the
user committed: the query, the filters, and when it ran. The user can run an
entry again, delete one entry, clear the log, or turn recording off. The log
is bounded (180 days and 1,000 entries, whichever is reached first) and never
leaves the machine (P3).

The engine owns the log (ADR-0015). The shell gets narrow commands and does
not open the database. Recording is not part of search: the desktop decides
when a search was committed (SPEC-0014 v0.6) and then calls `record_search`.
That call stays off the search path, so history does not change hits, scores,
order, or the S1–S6 budgets.

Done means: a headless test can open an engine on a temporary directory,
record and list entries, prove retention and real deletion, rebuild an index
without losing the log, and show that search still does not write or read it.

### 11.2 Scope

- **In:**
  - The `search_history` table in the metadata database, and one additive
    forward migration (SPEC-0006 R3).
  - `Engine::{record_search, list_search_history, delete_search_history,
    clear_search_history, search_history_enabled, set_search_history_enabled}`.
  - Retention of 180 days and 1,000 entries, enforced on every successful
    record and at startup.
  - The on-by-default setting, real deletion, and privacy redaction.
  - Six shell commands that each call one of those methods.
- **Out (and where it is handled instead):**
  - When the desktop records (Enter, open or reveal, dwell) → SPEC-0014 v0.6; from step S5.13 of
    plan `2026-12-25-search-ranking` on (ADR-0111), SPEC-0014-R147, without a dwell.
    The engine records only when asked, and refuses an empty query.
  - Rendering, keyboard behavior, confirmation dialogs, and `en`/`pt` strings
    → SPEC-0014 v0.6.
  - Ranking, snippets, and sessions → §9 and §10. History is not an input.
  - A user-facing retention or dwell setting. Changing 180 days or 1,000
    entries needs a new ADR (ADR-0045 decision 5). The 2 s dwell is fixed by
    SPEC-0014, not by this API.
  - Copying history out of a quarantined corrupt database → not in this
    section (§11.7 Q2). (v0.29) A rebuild of a damaged index copies no
    history (SPEC-0006-R82).

### 11.3 Requirements (EARS)

Accepted. Implemented by WP-7.10. Status stays `Open` until that work
lands; acceptance does not by itself mark a row Implemented.

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0002-R50 | The engine shall store search history only in a `search_history` table inside the metadata database (`seeky.db` in the per-user application data directory passed to `Engine::open`, R16), created by one forward-only migration that adds that table and its index and no other column or table. The migration shall follow SPEC-0006 R3 (one `IMMEDIATE` transaction that also sets `PRAGMA user_version` to exactly the previous implemented version plus one). A database already at that version shall open with no DDL. A database whose `user_version` is newer shall fail with `StoreError::SchemaTooNew` and shall not be written. The table shall have no foreign key to a generation, file, root, passage, or other index table. A fresh database shall include the table. Existing rows of every pre-existing table shall be unchanged. | store `history_migration_adds_only_search_history`; store `history_migration_leaves_existing_rows_unchanged`; store `current_history_schema_open_runs_no_ddl`; store `newer_than_history_schema_is_refused_without_writes`; store `fresh_database_includes_search_history`; store `history_table_has_no_generation_foreign_key` | Implemented |
| SPEC-0002-R51 | When `record_search` accepts a query, the engine shall store exactly three pieces of data: the query text byte for byte as passed, the canonical metadata-filter encoding of §11.4 (the active filters only), and the UTC timestamp in Unix milliseconds taken from the engine clock at insert. It shall store no result list, document or passage identifier, snippet, file name, absolute or relative result path, score, session id, or other column. A folder predicate shall be stored as the submitted `root_id` and `relative_prefix`, never as an absolute path. Extensions shall be stored in the validated lowercase sorted unique form; the query text shall not be trimmed, case-folded, or Unicode-normalized. A stored row whose filter JSON or timestamp is malformed shall not be listed, shall not panic, and shall be removed on the next open. | store `record_stores_exact_query_and_canonical_filters`; store `record_preserves_unicode_and_internal_whitespace`; store `record_stores_utc_millis_from_the_injected_clock`; store `record_does_not_store_results_ids_snippets_or_paths`; store `canonical_filter_json_is_stable_and_round_trips`; store `history_stores_folder_prefix_not_an_absolute_path`; store `malformed_history_row_is_not_listed_and_is_removed_on_open` | Implemented |
| SPEC-0002-R52 | If the query is empty or contains only Unicode whitespace (`trim` is empty), then `record_search` shall write nothing and return `Ok(None)`. If history is disabled, then `record_search` shall write nothing and return `Ok(None)`. If the filter is present but invalid under §9.4.3 (extension grammar, bound order, or folder-prefix grammar), then `record_search` shall write nothing and return `EngineError::InvalidInput` naming only the field. An unknown `root_id` shall not be `NotFound` on record: the entry may outlive the root. `None` and an empty filter shall both be valid and mean no predicates. | store `whitespace_only_query_is_not_stored`; engine `disabled_history_records_nothing`; engine `invalid_filter_is_invalid_input_and_writes_nothing`; engine `invalid_filter_error_names_the_field_not_the_query`; engine `unknown_root_is_still_recorded` | Implemented |
| SPEC-0002-R53 | When `record_search` is called again with the same exact query and the same canonical filters (`(query, filters_json)`), the engine shall insert a new row with a new id and the current timestamp and securely delete (R55) every prior row with the same `(query, filters_json)` in the same `IMMEDIATE` transaction, so each distinct `(query, filters_json)` pair appears at most once and moves to the top without consuming an extra retention-cap slot. Same query with different filters shall remain distinct entries. During `Engine::open` retention, any pre-existing duplicate `(query, filters_json)` rows shall be deduplicated with the R55 mechanism, keeping only the single newest row (`recorded_at_ms` descending, then `id` descending), before applying age and cap eviction. `list_search_history` shall return every remaining well-formed row ordered by `recorded_at_ms` descending, then `id` descending. | engine `repeated_query_replaces_previous_entry`; engine `same_query_with_different_filters_stays_distinct`; engine `dedup_on_open_keeps_newest_entry`; store `dedup_replaced_row_is_absent_from_the_store_files`; engine `list_is_newest_first_then_id_descending` | Implemented |
| SPEC-0002-R54 | The engine shall enforce both retention limits on every successful `record_search` and during `Engine::open`, using a fixed 180-day age and a fixed cap of 1,000 entries, whichever is reached first. An entry is older than 180 days only when its timestamp is strictly less than now minus 180 × 86,400 seconds; an entry at exactly that instant shall be kept. While more than 1,000 entries remain, the oldest (`recorded_at_ms` ascending, then `id` ascending) shall be deleted until 1,000 remain. The row inserted by the current `record_search` shall not be deleted by that call's cap. Every row removed by age or by the cap, on record and on open, shall be deleted with the R55 mechanism and not by a plain `DELETE`. Open applies that age and cap eviction when the key is absent or `1`, and also when the value is anything other than absent, `1`, and `0`. The value `0` takes the R56 wipe instead. That other value does not skip the age and cap eviction and does not take the wipe. Neither limit shall be a setting, a snapshot field, or a shell argument. Changing either limit needs a new ADR. The production clock is the system UTC clock; tests inject a clock. `Engine::open`'s signature is unchanged. | store `entry_at_exactly_180_days_is_kept`; store `entry_older_than_180_days_is_deleted_on_record_and_on_open`; store `one_thousand_first_entry_drops_the_oldest`; store `inserting_record_keeps_the_new_row`; store `retention_runs_on_open_without_a_caller_write`; store `retention_limits_are_fixed_constants`; property `retention_never_exceeds_the_caps`; store `age_evicted_query_is_absent_from_the_store_files`; store `cap_evicted_query_is_absent_from_the_store_files` | Implemented |
| SPEC-0002-R55 | `delete_search_history` shall remove that one row if it exists and shall succeed without changing other rows when the id is unknown. `clear_search_history` shall remove every history row and shall succeed when the table is already empty. Every removal of a history row shall use one mechanism, including `delete_search_history`, `clear_search_history`, `set_search_history_enabled(false)`, age and cap eviction on record and on open (R54), the open-path wipe when `search.history.enabled` is `0` (R56), and removal of a malformed row on open (R51). The writer connection sets `PRAGMA secure_delete = ON` only for that history-deleting transaction, overwrites `query` and `filters_json` in that transaction before `DELETE`, restores `secure_delete` to OFF before the next non-history command, and checkpoints the WAL (`PASSIVE` after the commit; `TRUNCATE` on clear, on retention that deletes rows, on the open-path wipe, and on shutdown). After `Engine::shutdown`, a byte scan of `seeky.db`, `seeky.db-wal`, and `seeky.db-shm` shall not contain the deleted query's UTF-8 bytes. When the exit could not finish the rebuild or its last checkpoint within the limit of SPEC-0006-R68 (the writer still runs, or a reader holds the WAL), that shall hold after the next `Engine::shutdown` instead: the deleting transaction notes in `store_meta` (`history_rebuild_due`) that the rebuild of the history table is due, and the rebuild removes the note (v0.19, ADR-0099). Index deletes shall not run with `secure_delete` left on. | store `delete_one_removes_only_that_entry`; store `delete_unknown_id_is_idempotent`; store `clear_removes_every_entry`; store `cleared_query_is_absent_from_the_store_files`; store `deleted_query_is_absent_from_the_store_files`; store `age_evicted_query_is_absent_from_the_store_files`; store `cap_evicted_query_is_absent_from_the_store_files`; store `open_path_wipe_query_is_absent_from_the_store_files`; store `history_rebuild_is_owed_until_it_is_done`; store `secure_delete_is_off_for_index_writes` | Implemented |
| SPEC-0002-R56 | History shall be enabled when the `settings` key `search.history.enabled` is absent. The value `1` means enabled and `0` means disabled. `search_history_enabled()` shall return `true` only when the key is absent or `1`, and `false` when the value is `0` or any other value. Any other value shall make `record_search` return `Ok(None)` and write nothing, shall not change the key, and shall not take the open-path wipe; open shall still age- and cap-evict with the R55 mechanism (R54). `set_search_history_enabled(false)` shall, in one `IMMEDIATE` transaction, store `0` and delete every history row with the R55 mechanism, so recording has already stopped when the call returns; if that transaction fails, the key and the rows shall be unchanged. `set_search_history_enabled(true)` shall store `1` and shall not recreate deleted rows. When open finds the key equal to `0` and rows still present, it shall delete them with the R55 mechanism. | engine `missing_enabled_key_means_on`; engine `disabling_history_stops_recording_and_deletes_in_one_transaction`; engine `failed_disable_keeps_the_rows_and_the_flag`; engine `enabling_history_does_not_restore_deleted_rows`; engine `disabled_history_with_rows_is_cleared_on_open`; store `open_path_wipe_query_is_absent_from_the_store_files`; engine `unknown_enabled_value_does_not_record_or_delete` | Implemented |
| SPEC-0002-R57 | Reindex, generation begin, promote, abandon, and collect, model change, and root add or remove shall not delete, rewrite, or truncate `search_history`. A rebuild that keeps `seeky.db` shall keep the log. History shall be cleared with the index only when the user deletes the application data directory, or when a later user-requested erase of the index also clears history in that same user action. This section adds no erase-index command. Quarantine of a corrupt database shall not copy history rows into the replacement database. (v0.29, ADR-0122) A rebuild of a damaged index (SPEC-0006-R82) shall copy no history row into the new database, and deletes the damaged file with its history. From step S2.4 of plan `2026-12-26-rebuild-damaged-index` on, there is no quarantine. | engine `reindex_and_generation_rebuild_keep_history`; engine `remove_root_keeps_history`; store `history_rows_survive_in_the_same_database_file`; store `quarantine_does_not_copy_history_into_the_new_database` | Implemented; the change of v0.29 is open with SPEC-0006-R82 |
| SPEC-0002-R58 | History text and filter JSON shall not appear in tracing spans, error `Display` text, `SearchTelemetry`, `EngineConfigSnapshot`, crash or diagnostic strings, or benchmark outputs. Spans for history may carry counts, ids, durations, and the enabled flag only. `config_snapshot` bytes shall be unchanged by recording an entry or toggling the setting (no schema bump). `search`, `search_with`, and `start_search` shall not insert, delete, or read history rows for ranking. `tools/seeky-bench` shall not call the history API. No history method shall send data over the network. | engine `history_spans_and_errors_omit_query_and_filters`; engine `config_snapshot_and_telemetry_omit_history`; engine `search_and_start_search_do_not_write_history`; engine `history_does_not_change_search_hits`; inspection `bench_does_not_reference_the_history_api` | Implemented |
| SPEC-0002-R59 | The session worker and `start_search` shall not call `record_search`. `record_search`, `delete_search_history`, `clear_search_history`, and `set_search_history_enabled` shall take the store writer only for their own transaction, shall not hold a search read snapshot or the inference lock, and shall not change the hits, scores, order, or errors of a search. Retention on open shall finish before watchers start; a retention failure shall return `EngineError::Storage` and shall not panic. | inspection `record_search_is_not_called_from_start_search`; engine `record_search_does_not_hold_inference_or_a_read_snapshot`; engine `history_does_not_change_search_hits`; engine `retention_failure_on_open_is_storage_and_does_not_panic` | Implemented |
| SPEC-0002-R60 | The shell shall expose `record_search`, `list_search_history`, `delete_search_history`, `clear_search_history`, `search_history_enabled`, and `set_search_history_enabled`. Each command body shall be one engine call plus argument mapping and shall not open `seeky.db`, link `rusqlite`, or decide retention. The webview capability set shall not change. History ids on the command boundary shall be decimal strings. | shell `shell_history_commands_call_one_engine_method`; inspection `shell_does_not_open_the_metadata_database`; shell `history_ids_cross_ipc_as_decimal_strings` | Implemented |

### 11.4 Interfaces

Types live in `seeky-core` (no `rusqlite`, SPEC-0001). The store implements
the table. `Engine` delegates. Names of private helpers are not normative.

#### 11.4.1 Constants

In `seeky-store`, not configurable:

```rust
pub const SEARCH_HISTORY_MAX_AGE: Duration = Duration::from_secs(180 * 24 * 60 * 60);
pub const SEARCH_HISTORY_MAX_ENTRIES: u64 = 1_000;
```

`24 * 60 * 60` is 86,400. There is no calendar-month arithmetic. There is no
settings key and no `Engine` argument for either constant.

#### 11.4.2 Engine API

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SearchHistoryId(i64); // AUTOINCREMENT rowid; never reused; never zero

pub struct SearchHistoryEntry {
    pub id: SearchHistoryId,
    pub query: String,                 // exact argument of the successful record
    pub filters: MetadataFilter,       // default when no predicate was stored
    pub recorded_at_ms: i64,           // UTC Unix milliseconds
}

impl Engine {
    /// `Ok(None)` when the query is empty or whitespace-only, when the key is
    /// `0`, or when `search.history.enabled` is any value other than absent
    /// or `1`. That call writes nothing (R52, R56). `Ok(Some(id))` when a
    /// row was inserted. Does not search.
    pub fn record_search(
        &self,
        query: &str,
        filters: Option<&MetadataFilter>,
    ) -> Result<Option<SearchHistoryId>, EngineError>;

    pub fn list_search_history(&self) -> Result<Vec<SearchHistoryEntry>, EngineError>;

    /// Unknown id is success and deletes nothing else.
    pub fn delete_search_history(&self, id: SearchHistoryId) -> Result<(), EngineError>;

    pub fn clear_search_history(&self) -> Result<(), EngineError>;

    /// `true` only when `search.history.enabled` is absent or `1`. `false`
    /// when the value is `0` or anything else (R56).
    pub fn search_history_enabled(&self) -> Result<bool, EngineError>;

    /// `false` stops recording and deletes every row in one transaction.
    pub fn set_search_history_enabled(&self, enabled: bool) -> Result<(), EngineError>;
}
```

`Engine::open` is unchanged. Test code injects the clock through a
store-level `HistoryClock` (`fn now_ms(&self) -> i64`). Production uses the
system UTC clock. A test constructor may exist behind `cfg(test)`; it is not
a shell command.

`list_search_history` uses a read connection and does not take the writer
lock. The four mutating methods and startup retention use the single writer
(SPEC-0006 §5.1) and do not hold a read snapshot across the transaction.

#### 11.4.3 Table

The migration is the next `user_version` after the `LATEST_SCHEMA` already
implemented in `crates/seeky-store/src/schema.rs` when the WP-7.10 migration
is written. Tests shall compute that predecessor; they shall not hard-code
4 or 5. On 2026-11-30 SPEC-0006 documents step 4 while this tree's
`LATEST_SCHEMA` is still 3, so the integer is whichever of those has landed
(§11.7 Q1). The DDL does not depend on the OCR tables.

```sql
CREATE TABLE search_history (
  id INTEGER PRIMARY KEY AUTOINCREMENT, -- SearchHistoryId; not reused
  query TEXT NOT NULL,                  -- exact submitted text
  filters_json TEXT NOT NULL,           -- canonical MetadataFilter, §11.4.4
  recorded_at_ms INTEGER NOT NULL       -- UTC Unix milliseconds
);
CREATE INDEX idx_search_history_recorded_at
  ON search_history(recorded_at_ms, id);
```

No other DDL in the step. The enabled flag is a row in the existing
`settings` table, not a new table:

| Key | Values | Absent key |
|---|---|---|
| `search.history.enabled` | `1` enabled, `0` disabled; any other value is not enabled (`search_history_enabled()` returns `false`, R56) | enabled |

The migration does not insert that key.

#### 11.4.4 Canonical filter JSON

One function in `seeky-core` encodes a `MetadataFilter`. The stored bytes are
UTF-8, compact (`:` and `,` only), with keys in this order and with nulls
present rather than omitted:

```json
{"extensions":["pdf"],"modified_after_ns":null,"modified_before_ns":null,"folder":{"root_id":"root-1","relative_prefix":"docs/"},"min_bytes":null,"max_bytes":null}
```

- `extensions` is a JSON array of strings, already sorted and deduplicated.
- Integer fields are decimal JSON numbers with no exponent and no fraction.
  They are the Rust `i64` / `u64` values, not f64.
- `folder` is `null` or `{"root_id":"<id>","relative_prefix":"<prefix>"}` in
  that key order. `root_id` and `relative_prefix` are JSON strings.
- No extra key, no whitespace, no trailing newline.
- The empty filter is `extensions` `[]` and every other field `null`.

Decoding that blob yields a `MetadataFilter` equal to the normalized input.
The public list API returns `MetadataFilter`, not the blob. The shell keeps
the filter JSON shape it already uses for `start_search`.

#### 11.4.5 Shell commands

| Command | Engine call | Arguments |
|---|---|---|
| `record_search` | `record_search` | `query` string, `filters` object or null |
| `list_search_history` | `list_search_history` | none; returns the entries, id as a decimal string |
| `delete_search_history` | `delete_search_history` | `id` decimal string |
| `clear_search_history` | `clear_search_history` | none |
| `search_history_enabled` | `search_history_enabled` | none; returns the R56 boolean (`false` for `0` and for any value other than absent and `1`) |
| `set_search_history_enabled` | `set_search_history_enabled` | `enabled` boolean |

An id that is not a decimal string of a positive `i64` is `InvalidInput`
before any store call. The command does not trim the query and does not drop
a whitespace query itself; the engine does (R52).

#### 11.4.6 Errors and spans

No new `EngineError` variant. History uses `InvalidInput` (field name only),
`Storage` for a failed transaction or retention failure, and `NotFound` is
not used for an unknown history id (R55).

Span names: `history.record`, `history.list`, `history.delete`,
`history.clear`, `history.retain`, `history.set_enabled`. Fields: `inserted`
(bool), `deleted` (count), `remaining` (count), `enabled` (bool),
`duration_ns`, and the history id. Never the query, the filter JSON, a
prefix, a path, or a document id (R13, R58).

### 11.5 Behavior details

1. **Record.** Reject whitespace, a disabled flag, or any
   `search.history.enabled` value other than absent, `1`, and `0` with
   `Ok(None)` and no write (R52, R56). That unknown value does not change
   the key. Validate a present filter only when recording. Insert one row
   with the clock's `now_ms`. Run retention. Return the new id. The insert
   and the retention deletes of that call commit in one transaction.
2. **Retention and deduplication order inside that transaction.** On a
   successful record, insert, then delete with the R55 mechanism, not a plain
   `DELETE`: any prior rows with the same `(query, filters_json)` and
   `id != inserted_id` (R53, ADR-0080), then rows with
   `recorded_at_ms < now_ms - SEARCH_HISTORY_MAX_AGE`, then while the count
   exceeds 1,000 the oldest row whose id is not the row just inserted. On
   open, with no insert: if `search.history.enabled` is `0`, delete every
   history row (the open-path wipe, R56). If the key is absent or `1`, remove
   malformed rows, deduplicate any legacy duplicate `(query, filters_json)`
   rows keeping only the newest (`recorded_at_ms DESC, id DESC`), and run the
   same age and cap deletes. A value other than absent, `1`, and `0` does not
   change the key and does not take that wipe; `record_search` returns
   `Ok(None)` and writes nothing, and `search_history_enabled()` returns
   `false`; open still runs malformed cleanup, deduplication, and those age
   and cap deletes with the R55 mechanism (R53, R54). Deduplication, age
   eviction, cap eviction, and that wipe each get the overwrite, scoped
   `secure_delete`, and checkpoint of R55. A disabled `record_search` still
   writes nothing (R52). The byte scans in §11.6.1 cover all deletion paths.
3. **Delete and clear.** The same R55 mechanism. Clear does not change the
   enabled flag. Delete of one row does not change the flag.
4. **Disable.** One transaction writes `0` and clears rows with the R55
   mechanism. A concurrent
   `record_search` is serialized by the single writer. If it runs before the
   disable transaction, the disable deletes that row too. If it runs after,
   it returns `Ok(None)`. The end state is disabled and empty.
5. **Enable.** Write `1`. Do not insert rows.
6. **List.** Skip malformed rows. Do not delete them on the read path; open
   removes them with the R55 mechanism (R51).
7. **Search.** No search method reads or writes the table. Inserting a
   history row whose query equals a later search does not change that
   search's hits (R58, R59).
8. **Reindex and roots.** Those paths do not issue SQL against
   `search_history` (R57).
9. **Open.** Migrate, then retain, then the rest of open. Retention failure
   aborts open (R59).

### 11.6 Acceptance

#### 11.6.1 Tests to write first

Hardware-free, in `crates/seeky-store` and `crates/seeky-engine` (engine
tests under `crates/seeky-engine/tests/`). Temporary directories, an injected
clock, no network, no sleep. The requirement id is in the test name or a doc
comment. The byte-scan sentinel is at least 16 bytes and is not a substring
of the schema SQL.

| Test | Requirement IDs |
|---|---|
| `history_migration_adds_only_search_history` | R50 |
| `history_migration_leaves_existing_rows_unchanged` | R50 |
| `current_history_schema_open_runs_no_ddl` | R50 |
| `newer_than_history_schema_is_refused_without_writes` | R50 |
| `fresh_database_includes_search_history` | R50 |
| `history_table_has_no_generation_foreign_key` | R50 |
| `record_stores_exact_query_and_canonical_filters` | R51 |
| `record_preserves_unicode_and_internal_whitespace` | R51 |
| `record_stores_utc_millis_from_the_injected_clock` | R51 |
| `record_does_not_store_results_ids_snippets_or_paths` | R51 |
| `canonical_filter_json_is_stable_and_round_trips` | R51 |
| `history_stores_folder_prefix_not_an_absolute_path` | R51 |
| `malformed_history_row_is_not_listed_and_is_removed_on_open` | R51 |
| `whitespace_only_query_is_not_stored` | R52 |
| `disabled_history_records_nothing` | R52 |
| `invalid_filter_is_invalid_input_and_writes_nothing` | R52 |
| `invalid_filter_error_names_the_field_not_the_query` | R52 |
| `unknown_root_is_still_recorded` | R52 |
| `repeated_query_replaces_previous_entry` | R53 |
| `same_query_with_different_filters_stays_distinct` | R53 |
| `dedup_on_open_keeps_newest_entry` | R53 |
| `dedup_replaced_row_is_absent_from_the_store_files` | R53, R55 |
| `list_is_newest_first_then_id_descending` | R53 |
| `entry_at_exactly_180_days_is_kept` | R54 |
| `entry_older_than_180_days_is_deleted_on_record_and_on_open` | R54 |
| `one_thousand_first_entry_drops_the_oldest` | R54 |
| `inserting_record_keeps_the_new_row` | R54 |
| `retention_runs_on_open_without_a_caller_write` | R54 |
| `retention_limits_are_fixed_constants` | R54 |
| `retention_never_exceeds_the_caps` (property) | R54 |
| `age_evicted_query_is_absent_from_the_store_files` | R54, R55 |
| `cap_evicted_query_is_absent_from_the_store_files` | R54, R55 |
| `delete_one_removes_only_that_entry` | R55 |
| `delete_unknown_id_is_idempotent` | R55 |
| `clear_removes_every_entry` | R55 |
| `cleared_query_is_absent_from_the_store_files` | R55 |
| `deleted_query_is_absent_from_the_store_files` | R55 |
| `secure_delete_is_off_for_index_writes` | R55 |
| `history_rebuild_is_owed_until_it_is_done` | R55 |
| `missing_enabled_key_means_on` | R56 |
| `disabling_history_stops_recording_and_deletes_in_one_transaction` | R56 |
| `failed_disable_keeps_the_rows_and_the_flag` | R56 |
| `enabling_history_does_not_restore_deleted_rows` | R56 |
| `disabled_history_with_rows_is_cleared_on_open` | R56 |
| `open_path_wipe_query_is_absent_from_the_store_files` | R55, R56 |
| `unknown_enabled_value_does_not_record_or_delete` | R54, R56 |
| `reindex_and_generation_rebuild_keep_history` | R57 |
| `remove_root_keeps_history` | R57 |
| `history_rows_survive_in_the_same_database_file` | R57 |
| `quarantine_does_not_copy_history_into_the_new_database` | R57 |
| `history_spans_and_errors_omit_query_and_filters` | R58 |
| `config_snapshot_and_telemetry_omit_history` | R58 |
| `search_and_start_search_do_not_write_history` | R58 |
| `history_does_not_change_search_hits` | R58, R59 |
| `bench_does_not_reference_the_history_api` (inspection) | R58 |
| `record_search_is_not_called_from_start_search` (inspection) | R59 |
| `record_search_does_not_hold_inference_or_a_read_snapshot` | R59 |
| `retention_failure_on_open_is_storage_and_does_not_panic` | R59 |
| `shell_history_commands_call_one_engine_method` | R60 |
| `shell_does_not_open_the_metadata_database` (inspection) | R60 |
| `history_ids_cross_ipc_as_decimal_strings` | R60 |

`cleared_query_is_absent_from_the_store_files`,
`deleted_query_is_absent_from_the_store_files`,
`age_evicted_query_is_absent_from_the_store_files`,
`cap_evicted_query_is_absent_from_the_store_files`, and
`open_path_wipe_query_is_absent_from_the_store_files` shut the engine down,
then scan `seeky.db`, `seeky.db-wal`, and `seeky.db-shm`. They do not sleep.
Retention and the open-path wipe are not exempt from that scan.

`unknown_enabled_value_does_not_record_or_delete` stores a value other than
absent, `1`, and `0`. `record_search` returns `Ok(None)` and writes nothing,
and the key is unchanged. An in-policy row remains. An over-age row is still
removed with the R55 mechanism. Open does not take the R56 wipe.
`search_history_enabled()` returns `false`.

#### 11.6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| None | History is a single-row write off the search path. No S*, I*, R*, D*, O*, V*, or Q* behavior changes. | N/A | N/A | N/A |

`secure_delete` stays off for index writes (R55), so indexing I/O is
unchanged. A history delete's extra page writes and checkpoint are not on
the query path (R59). Goldens `golden_lexical` and `golden_hybrid_cpu` are
unchanged. No quality claim.

#### 11.6.3 Inspection

- No engine crate depends on `tauri`. History commands live in the shell and
  call `Engine` only (R60, ADR-0015).
- `cargo tree` for the shell still excludes `rusqlite` (R8, R60).
- `EngineConfigSnapshot` schema stays 2. History adds no snapshot field (R58).
- `tools/seeky-bench` has no reference to the history methods (R58).
- `start_search` and the session worker have no call to `record_search` (R59).
- The two retention constants appear only as the named constants in §11.4.1.

### 11.7 Risks and open questions

Nothing here blocks acceptance. The requirements already pick the
conservative option. The orchestrator records each choice in the decision
log; this draft does not edit that file.

| # | Item | Chosen in this draft | Decides | Blocks acceptance? |
|---|---|---|---|---|
| 1 | **Schema integer.** SPEC-0006 step 4 (`user_version` 4) is specified; this tree's `LATEST_SCHEMA` is still 3. | The migration is `LATEST_SCHEMA + 1` at the WP-7.10 commit (§11.4.3). It must not share a predecessor with the OCR step. The orchestrator sequences the two commits. | Orchestrator, before the migration merges | No |
| 2 | **Damaged database.** Its history is in the damaged file. | (v0.29, ADR-0122) The rebuild of SPEC-0006-R82 copies no history row and deletes the damaged file, so the history goes (R57). Until step S2.4 of plan `2026-12-26-rebuild-damaged-index`, `quarantine_and_recreate` moves the file aside; no rows are copied out of it. | SPEC-0006 owner | No |
| 3 | **Deletion mechanism.** ADR-0045 decision 6: deleted entries must not be recoverable from the store file. The spec chooses the mechanism. | Every history deletion uses scoped `secure_delete`, an in-transaction overwrite of `query` and `filters_json`, and a WAL checkpoint (R55). That includes delete-one, clear, `set_search_history_enabled(false)`, age and cap eviction on record and on open (R54), the open-path wipe when `search.history.enabled` is `0` (R56), and malformed-row removal on open (R51). Proved by a byte scan of `seeky.db`, `seeky.db-wal`, and `seeky.db-shm` after shutdown, including `age_evicted_query_is_absent_from_the_store_files`, `cap_evicted_query_is_absent_from_the_store_files`, and `open_path_wipe_query_is_absent_from_the_store_files`. Not a process-wide `secure_delete`, so index deletes stay as they are. | Acceptance reviewer | No |
| 4 | **Filter encoding and folder predicate.** Decision 2 stores the active filters and also says no paths. | Canonical JSON of `MetadataFilter` (§11.4.4). A folder predicate keeps `root_id` and `relative_prefix` because that is the filter the user set. Absolute paths and `ResolvedFilter` are not stored. | Acceptance reviewer | No |
| 5 | **Enabled flag and unknown values.** | Existing `settings` key `search.history.enabled`. Absent or `1` means on, and `search_history_enabled()` returns `true`. The value `0` means off, returns `false`, and open wipes remaining rows (R56). Any other value makes `record_search` return `Ok(None)` and write nothing, does not change the key, and does not take that wipe. Open still age- and cap-evicts it with the R55 mechanism (R54). `search_history_enabled()` returns `false` for it, so the Settings switch shows off (SPEC-0014 R76). | Acceptance reviewer | No |
| 6 | **Ids.** A reused SQLite rowid could make a stale delete hit a newer entry. JSON numbers above 2^53 are not safe in the webview. | `AUTOINCREMENT`, and decimal strings on the command boundary (R50, R60). | Acceptance reviewer | No |
| 7 | **Timestamp unit and the 180-day boundary.** | UTC Unix milliseconds. 180 × 86,400 seconds, strict `<` (R54). The new row survives the cap on the call that inserted it. | Acceptance reviewer | No |
| 8 | **No query-length cap.** A committed query is stored whole. Truncation would violate "exactly as submitted". The row cap bounds the count, not the row width. | No maximum length in this version. A later ADR can add one if a measurement requires it. | Acceptance reviewer | No |

**Document note.** SPEC-0006 owns `user_version` prose. This section specifies
the history step because WP-7.10's owned migration lands in `schema.rs`. The
orchestrator should add a SPEC-0006 changelog sentence when the integer is
known. This draft cannot edit SPEC-0006.

## 12. API v2.2 — single-slot `Refined` handoff (Open)

### 12.1 Problem and goal

The two-tier live search of R28 fires Tier 2 from the desktop after a settle
delay, as a fresh `start_search` with no `stop_after` cap. Without a handoff,
that second call re-runs FTS5, the filename scan, the vector scan, hydration,
dedupe, aggregation, and snippets for a request the same process finished a
moment earlier, and the UI can fall back from `Refined` to `Instant` while it
does. Keeping a paused session open instead would hold a generation lease and
a worker slot across the user's think-time, against R33 and R34.

R61 keeps one bounded record of the finished `Refined` emission, keyed by a
digest and verified against the generation and the store's change sequence, so
R62 can serve the upgrade from it without a lease, a transaction, or a second
retrieval pass. A miss is a full pass: the behaviour of R26–R49 is unchanged
whenever no record matches.

### 12.2 Requirements (EARS)

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0002-R61 | When a session's `Refined` emission has been delivered, the engine shall keep at most one process-local handoff record of it, keyed by the SHA-256 digest of the normalised query together with the filter, limit, and ranking-config hashes and the offset from UTC of the request (R72) and bound to the index generation id and store change sequence it was computed on, so that a later `start_search` for the same normalised request is served from it; the record shall hold no plaintext query (R44), no document or passage text, and no user path, shall hold no generation lease, read snapshot, transaction, or worker slot, shall be dropped on a generation change, on any store change, on memory pressure, and on `clear_query_cache`, and a miss shall fall back to a full pass with no error and no change to R26–R49. | integration `tier2_rerank_upgrade_reuses_refined_handoff_without_running_retrieval`; inspection: the record holds a digest, ids, and the computed result only | Implemented |
| SPEC-0002-R62 | When `start_search` is served from the R61 record, the session shall run only the `Reranked` stages over the retained `Refined` state, reuse each unchanged hit's `Refined` snippet, and emit exactly one update carrying the complete result list with stage `Reranked` and `is_final = true`, followed by one terminal `Finished`; it shall emit no `Instant`, `Hybrid`, or `Refined` update, so a view already showing `Refined` for that request cannot regress, and the emitted hits, scores, and order shall equal the blocking ranking pass over the same inputs (R37). This qualifies R28's `Instant`-first and one-emission-per-budget rules for this case only; R29, R33, R34, R35, and R36 apply unchanged. | integration `tier2_rerank_upgrade_reuses_refined_handoff_without_running_retrieval`; integration `final_emission_equals_blocking_ranking_pass` stays green | Implemented |

### 12.3 Acceptance

The R37 equality suite of §10.6.1 stays green with the record enabled and
disabled, and every test of R28, R30, and R33 passes unchanged. No new store
format, persisted file, command, or wire payload is introduced: the record is
process-local and dies with the process.

## 13. API v2.3 — preview rendering, neighbor-passage text context, and PDF highlight boxes (ADR-0084)

### 13.1 Contracts and DTOs

Additive preview DTOs live in `seeky-core` and are re-exported by `seeky-engine`:

- `TextContextWindow`: `{ before: String, snippet: String, after: String, leading_truncated: bool, trailing_truncated: bool, aligned: bool }`.
- `PreviewKind`: `Pdf | Image | Markdown | Html | Document | Spreadsheet | Presentation | Text` (`snake_case` serialization).
- `PreviewInfo`: `{ kind: PreviewKind, pages: Option<u32> }`.
- `PreviewPage`: `{ page: u32, page_count: u32, width: u32, height: u32, rgb: Vec<u8> }` (redacted `Debug`, never serialized to JSON directly across IPC).
- `NormalizedRect`: `{ x: f32, y: f32, width: f32, height: f32 }` in `[0.0, 1.0]` top-left rendered-image space.
- `PreviewPageHighlights`: `{ page: u32, page_count: u32, has_text_layer: bool, rects: Vec<NormalizedRect> }`.
- `PreviewSource`: `{ kind: PreviewKind, content: String, truncated: bool, bytes_read: u64 }` (redacted `Debug`, bounded to 512 KiB).
- `PreviewHtml`: `{ html: String, truncated: bool, bytes_read: u64, match_count: u32, has_first_hit: bool, has_passage: bool (R81), external_resources_blocked: bool }` (redacted `Debug`, sanitized HTML with strict inner meta-CSP and `<mark class="seeky-hit">` highlights).
- `PreviewOffice`: internally tagged `#[serde(tag = "kind", rename_all = "snake_case")]` (`Document { blocks, truncated, bytes_read }` | `Spreadsheet { sheets, active_sheet, truncated, bytes_read }` | `Presentation { slides, active_slide, thumbnail_data_url, truncated, bytes_read }`) with redacted `Debug` (counts and byte lengths only).

### 13.2 Requirements (EARS)

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0002-R63 | `Engine::preview_text_context(doc_id, chunk_id, snippet_start_utf8, snippet_end_utf8, max_bytes)` shall resolve `doc_id` in the store, read and decompress only the winning passage (`chunk_id`) and its immediate neighbors (`ordinal - 1..=ordinal + 1`) when `chunk_id` is valid for `doc_id` (or the opening 1–2 passages when `chunk_id` or the passage-relative UTF-8 offsets are absent/invalid), stitch them with `stitch_document`'s overlap rules, and return a bounded `TextContextWindow` (default 8,192 bytes, clamped to 16,384 bytes) trimmed at valid UTF-8 code-point boundaries without decompressing the full document. | unit `preview_text_context_aligns_passage_offsets_in_multi_chunk_documents`; unit `preview_text_context_reads_only_neighbor_passages`; unit `preview_text_context_handles_ocr_accents_and_astral_characters`; unit `preview_text_context_falls_back_when_chunk_or_offsets_are_invalid` | Implemented |
| SPEC-0002-R64 | `Engine::preview_info(doc_id)` shall resolve the indexed document without decompressing its passages and return `PreviewInfo`: `PreviewKind::Pdf` with PDFium page count, `PreviewKind::Image` with `Some(1)` for supported standalone image formats (`png`, `jpg`, `jpeg`, `webp`, `tif`, `tiff`, `bmp`; a TIFF gives the number of its pages, SPEC-0009-R39), `PreviewKind::Markdown` with `None` for `md`/`markdown`, `PreviewKind::Html` with `None` for `html`/`htm`, `PreviewKind::Document` with `None` for `docx`/`odt`, `PreviewKind::Spreadsheet` with `None` for `xlsx`/`xls`/`ods`, `PreviewKind::Presentation` with `None` for `pptx`/`odp`, or `PreviewKind::Text` with `None`, returning `Ok(None)` when missing or when PDFium is unavailable. | unit `preview_info_reports_pdf_pages_and_image_single_page`; unit `preview_page_without_pdfium_returns_no_preview` | Implemented |
| SPEC-0002-R65 | `Engine::preview_page(doc_id, page, max_width)` shall run PDF page rendering on a dedicated single-thread preview worker holding at most one open `PdfDocument` slot keyed by `(path, modified_ns, len)`, shall clamp `page` to `1..=page_count`, shall cap rendered images at 6,000,000 pixels, shall decode a standalone image, of a TIFF the asked page, with EXIF orientation applied before downscaling, shall return `Ok(None)` for non-previewable documents, missing PDFium, or malformed inputs without panicking, and shall never log paths, terms, or document text. | unit `preview_page_clamps_page_to_document_range`; unit `preview_page_reuses_open_pdf_across_page_flips_and_evicts_on_change`; unit `preview_page_rejects_a_non_previewable_document`; unit `preview_page_respects_pixel_caps`; unit `preview_page_does_not_log_terms_text_or_paths`; unit `image_preview_uses_decode_caps_and_respects_exif_orientation`; unit `preview_page_never_panics_on_malformed_input` | Implemented |
| SPEC-0002-R66 | `Engine::preview_page_highlights(doc_id, page, marks)` shall match the `marks` of R76, at most 64 of them, over PDFium `PdfPageText::chars()` on the dedicated preview worker, transform matched `loose_bounds()` boxes from PDF bottom-left space (accounting for `/CropBox` origin and `/Rotate` 0°/90°/180°/270°) into `[0.0, 1.0]` top-left normalized rectangles merged per line, and return `has_text_layer: false` with empty `rects` when no text layer exists. Only whole words are matched, or the start of a word where a mark says so, folded by the one folder of `seeky-core` and without a regular expression. | unit `shared_unicode_folding_matches_existing_search_behavior`; unit `pdf_preview_highlights_literal_and_folded_terms`; unit `pdf_preview_highlight_rects_stay_normalized_and_handle_rotation_and_cropbox`; unit `pdf_preview_without_a_text_layer_returns_no_highlights`; unit `pdf_preview_semantic_only_hit_gets_no_invented_mark`; unit `pdf_preview_highlight_terms_and_rects_are_bounded` ; unit `pdf_preview_marks_a_plural_and_no_part_of_a_word` | Implemented |
| SPEC-0002-R67 | `Engine::preview_markdown_source(doc_id, max_bytes)` and `Engine::preview_html(doc_id, marks, max_bytes)` shall resolve `doc_id` without exposing paths, read at most a clamped `max_bytes` (default 256 KiB, hard cap 512 KiB) via `seeky-extract`'s encoding-aware decoder, flag `truncated` when the file exceeds the cap, sanitize HTML with a zero-dependency streaming sanitizer (stripping scripts, iframes, objects, embeds, refresh meta tags, `on*` handlers, `javascript:`/`vbscript:`/`data:text/html` URLs, and all remote `http(s)://`/`//` URLs and CSS `@import`/`url(...)`; inlining bounded local `<link rel="stylesheet">` (≤ 128 KiB/file, ≤ 256 KiB total) and local raster `<img>` assets (≤ 512 KiB/image, ≤ 1 MiB total, never SVG) strictly within the HTML file's canonicalized parent directory; preserving local `<style>`; injecting strict meta-CSP and a low-specificity `:where(html, body)` typographic fallback; and setting `external_resources_blocked` when scripts or remote assets are omitted, excluding plain `<a href>` hyperlinks), wrap the matches of the `marks` of R76, at most 64 of them, inside text nodes with `<mark class="seeky-hit">` (`id="seeky-first-hit"` on the first hit) without panicking on malformed/truncated markup, and never log paths, marks, or document content. Only whole words are matched, or the start of a word where a mark says so; words in a row are not matched across the border of a tag. (ADR-0111) R81 adds the anchor of the passage. | unit `preview_info_classifies_markdown_and_html_documents`; unit `preview_markdown_source_enforces_byte_cap_and_flags_truncation`; unit `html_sanitizer_strips_scripts_handlers_iframes_and_remote_urls`; unit `html_sanitizer_preserves_local_styles_and_injects_strict_csp`; unit `html_highlighter_marks_folded_terms_only_in_text_nodes_and_sets_first_hit_id`; unit `html_sanitizer_never_panics_on_malformed_or_truncated_markup`; unit `preview_markdown_and_html_never_log_paths_terms_or_content`; unit `html_preview_inlines_local_css_and_raster_images_within_parent_dir`; unit `html_preview_rejects_path_traversal_svg_and_oversized_local_assets`; unit `html_sanitizer_flags_external_resources_without_false_positives_on_links`; unit `html_sanitizer_injects_low_specificity_typographic_fallback` ; unit `html_preview_marks_a_plural_and_no_part_of_a_word` | Implemented |
| SPEC-0002-R68 | `Engine::preview_office(doc_id, sheet_hint, row_hint, slide_hint)` shall resolve `doc_id` without exposing paths, dispatch by lowercase extension (`docx`, `odt`, `xlsx`, `xls`, `ods`, `pptx`, `odp`), enforce `zip_support` decompression limits on ZIP containers and strict structural caps (documents: ≤ 400 blocks, ≤ 128 KiB text, raster-only PNG/JPEG/GIF/WebP/BMP images ≤ 256 KiB each and ≤ 1 MiB total, never SVG; spreadsheets: ≤ 16 sheets, ≤ 200 rows per sheet windowed around `row_hint` on the active sheet, ≤ 32 columns, bounded ODS repeat expansion; presentations: ≤ 100 slides windowed around `slide_hint` plus optional ≤ 256 KiB raster cover thumbnail), return `Ok(None)` for unsupported, malformed, truncated, encrypted, or oversized files without panicking, redact document text/cells/notes/images from `Debug`, and never log paths or document content. | unit `preview_info_classifies_office_and_odf_documents`; unit `office_preview_extracts_docx_structure_and_bounded_raster_images`; unit `office_preview_extracts_odt_structure_and_blocks_svg_images`; unit `office_preview_extracts_xlsx_and_ods_sheets_with_row_hint_windowing`; unit `office_preview_extracts_pptx_and_odp_slides_notes_and_thumbnail`; unit `office_preview_rejects_zip_bomb_malformed_and_oversized_containers`; unit `preview_office_never_logs_paths_or_content_and_redacts_debug` | Implemented |
| SPEC-0002-R69 | `Engine::search`, `Engine::search_with`, `Engine::search_ranked`, and a search session shall run one ranking pipeline (SPEC-0010 §5.1) with the `RankingConfig` that the engine holds, the same query environment (clock, extensions, roots), the same text for the query embedding, and the same installed models, so that one request over one index generation, with the same component outcomes (R37), gives the same final hits, scores, and order from each of them. The engine shall hold no other ranking. A blocking call counts as a use of the reranker, starts to load one that was released, as a session does, and gives a stage panic as the typed error `Internal`, never as an unwinding. | integration `every_entry_point_returns_the_list_of_the_session`; integration `a_typed_filter_is_not_embedded_on_any_entry_point`; integration `a_blocking_search_is_a_use_of_the_reranker`; integration `stage_panic_terminates_without_poisoning_the_engine`; inspection: `seeky-search` has no function that ranks without a `RankingConfig` | Implemented (v0.20, ADR-0105) |
| SPEC-0002-R70 | `Engine::derived_sets` shall name each set that the store derives from the index and that can change an order (today: the common terms of SPEC-0006-R44 and the identities of SPEC-0006-R71), with the version of the rules that made it and whether it is current; `Engine::wait_for_derived_sets(timeout)` shall have each set made again that other rules made, or that was made from another number of passages than the active generation has now (without the 20 % band of SPEC-0006-R44, so that two indexes of one corpus have equal sets), and shall return `true` when this is done, and `false` at the timeout. Neither is a shell command, and neither returns a term of the index. | integration `derived_sets_name_their_rules_and_state`; integration `an_index_with_an_old_derived_set_becomes_current` | Implemented (v0.20, ADR-0105) |
| SPEC-0002-R71 | (ADR-0106) A `SearchHit` for a file without text shall carry `unit` with the value `file`; its `chunk_id`, `start`, and `end` shall be 0, its `page` absent, and its `snippet` empty. It shall carry `no_text`, the reason why the file has no text, as one value of a closed list: `empty`, `picture_too_small`, `not_recognized`, `no_text_found`, `recognition_failed`, `password`, `too_large`, `damaged`, `unsupported`, `not_read`. The reason shall follow from the typed outcome that indexing recorded for the file, by the table of §10.5.10, never from a message, and shall be absent when nothing was recorded; a file that was only renamed or moved shall keep it (SPEC-0007-R52). A hit for a passage shall carry neither field, so that it serializes as before. | integration `a_hit_for_a_file_names_why_it_has_no_text`; unit `a_hit_for_a_passage_serializes_as_before`; unit `every_recorded_outcome_has_one_reason`; integration `a_renamed_file_keeps_the_record_of_its_reading`; integration `a_renamed_scan_still_waits_for_its_recognition` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R72 | (ADR-0106) `SearchRequest` shall carry the optional `utc_offset_minutes`, the distance of the caller from UTC (positive to the east), and `start_search` shall take it as an optional argument. Every entry point shall pass it to the analyzer (SPEC-0010-R72); without it a day is a day in UTC, as before. A value beyond 24 hours shall fail with `InvalidInput`. | integration `the_offset_of_the_request_reaches_the_analyzer_on_every_entry_point`; unit `an_offset_beyond_a_day_is_invalid` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R73 | (ADR-0106) A `SearchHit` whose document has copies (SPEC-0010-R76) shall carry `copies`, with `count`, the number of other files with the same text that the same search may return, and `files`, up to 20 of them as `doc_id` and `path` in the order of SPEC-0010-R76. A hit without copies shall not carry the field. | integration `a_hit_names_its_copies`; unit `a_hit_without_copies_serializes_as_before` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R74 | (ADR-0106) When an index did not answer (SPEC-0010-R77), the `events` of the update shall say which one, and the search shall still end with its final list. `Engine::search` and `Engine::search_with` shall return the list of the others. | integration `a_session_says_which_index_did_not_answer` | Implemented (ADR-0106, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R75 | (ADR-0109) `SearchRequest` shall carry `typing`, false when absent, and `start_search` shall take it as an optional argument: the person is still writing the last word of the query. Every entry point shall pass it to the analyzer (SPEC-0010-R82), and a list that is kept for a second pass (R44) shall not be used for a request with the other value. | integration `typing_reaches_the_analyzer_on_every_entry_point`; unit `a_kept_list_is_not_shared_between_typing_and_not` | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R76 | (ADR-0109) Each update of a session that has results shall carry `marks`, the words to mark in the texts of these results: folded text, in which one space separates words in a row, and whether the last word is only the start of a word. They shall be the forms of the concepts as the full text searched them (SPEC-0006-R74), in the order of the query, at most 64, each of at most 64 characters, and the list shall be empty when the query has no word. A mark shall match whole words, and inside a text of a script without spaces (SPEC-0011-R12). The engine and the screen shall match them alike: both shall pass the same file of examples. A mark is text of the query: it shall never be logged. | integration `an_update_carries_the_words_to_mark`; unit `marks_are_bounded`; unit `marks_follow_the_shared_examples` (one in Rust, one in TypeScript) | Implemented (ADR-0109, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R77 | (ADR-0111) Each update of a session shall carry `typed_filters`, one entry for each piece of the query that the analyzer read as a filter (SPEC-0010-R17), in the order of the text, and an empty list when there is none: `kind` (`extension`, `folder`, or `modified`); `value`, the extensions as typed after `ext:`, the folder as typed after `in:` without quotes, or, for a date, the whole piece as typed; `start_utf8` and `end_utf8`, the bytes of the whole piece in the `query` that the caller sent; and for `modified` the bounds of that piece alone in UTC nanoseconds, `after_ns` and `before_ns`, each absent when the piece has none. A piece that stays text has no entry. `value` is text of the query and shall never be logged. | integration `an_update_names_the_typed_filters`; unit `a_typed_filter_has_the_bytes_of_its_piece` (accents and quotes); unit `words_that_stay_text_name_no_filter` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R78 | (ADR-0111) The final update of a session shall carry `meaning` when the search by meaning did not cover what a person expects, and shall not carry it otherwise. The first value that holds: `failed`, the semantic capability failed, the vector of the query could not be made, or the vectors did not answer (`NoVectors`, R74); `not_ready`, the capability is unavailable or provisioning, no model is loaded or installed, or the vectors of the index are of another model; `partial`, the vectors were asked and `passages_embedded` is below `passages_total`, each summed over all roots (`RootCoverage`, SPEC-0013 §4.4), also with a filter, and never while a root is `counting`. It is absent when the pass is not meant to ask by meaning (its stage budget ends before `Hybrid`, or the configured depth of the vectors is 0). Finding it shall not fail or change a search. | integration `an_update_says_when_meaning_covers_only_part`; integration `an_update_says_when_meaning_is_not_ready`; unit `a_failed_query_vector_is_said` (failing fake embedder) | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R79 | (ADR-0111) Each update shall carry `words` and `why`, and the final one `no_word`. `words` are the concepts of SPEC-0010-R78 as typed, in the order of the query, at most 64, and none for a query of filters only; each says in `whole_text` whether its search covered the whole text of the files, which it did not when SPEC-0010-R63 left the word out, when the full text did not answer (R74), or, from step S6.7 on, in a search for common words only (SPEC-0010-R95). `why` has one entry for each hit: its `hit_index` and, for each word that the file of the hit has, `word` (the place in `words`) and `in_name`, `in_folder`, and `in_text` (any passage of the file; for a word without `whole_text`, the passage of the hit), with the forms and starts that the ranking counts. `no_word` is true when there are words, each has `whole_text`, the names answered, and no file that the filters allow has one of them; it is false when that is not known, as with a quoted phrase, an operator, or a filter that acts after the ranking, unless no file of the index has a word. When only the names found a hit and the text of its file has a word, the passage shown shall be one with a word: the one with the most weight of words, then the lowest ordinal. The words are text of the query and shall never be logged. | integration `an_update_says_which_words_a_hit_has`; integration `a_hit_by_name_shows_a_passage_with_a_word`; unit `no_word_needs_both_indexes_to_answer` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R80 | (ADR-0111) Every update, from the first, shall carry for each hit of a file with text, up to `snippets.max_results` hits, its snippet (SPEC-0011) as `SearchHit.snippet` and one `HitSnippet`. `Instant` and `Hybrid` shall use the heuristic scorer and ask no model; `Refined` and `Reranked` use the configured scorer (SPEC-0010-R68). The snippets are made from the passages that the pass has read already (SPEC-0010-R64). A hit that SPEC-0011-R18 gives no snippet keeps an empty one. With `snippets.enabled` false there is none. | integration `every_emission_carries_its_snippets`; integration `an_identifier_query_has_snippets_in_its_last_list`; unit `the_first_lists_ask_no_snippet_model` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R81 | (ADR-0111) `Engine::preview_html` and `get_preview_html` shall take an optional `passage`; only its first 200 characters count. When it is found in the visible text of the sanitized HTML by the rules of SPEC-0014-R138, the engine shall put one empty anchor with `id="seeky-passage"` where it begins, and `PreviewHtml.has_passage` shall be true. Without a passage, or without a match, the HTML is that of R67 and `has_passage` is false. The passage is text of a document and shall never be logged. | unit `the_html_preview_anchors_the_passage`; unit `a_passage_that_is_not_found_leaves_the_first_mark`; unit `the_passage_is_found_by_the_shared_examples` | Implemented (ADR-0111, plan `2026-12-25-search-ranking`) |
| SPEC-0002-R82 | (Plan `2026-12-25-search-ranking`, step S6.2) A session whose pass reaches `Hybrid` or `Refined` shall search the names and the full text and embed the query at the same time, each on a thread of its own, and as early as S1 allows: all three start with the pass; when the measurement of step S6.2 shows a worse S1 with that, the embedding starts instead after the full text has answered or failed, and before the `Instant` list is handed to the consumer (the plan records which). The `Instant` list shall be sent as soon as the names and the full text have answered or failed (SPEC-0010-R77). It shall wait neither for the model, also while the model loads, nor for the embedding, nor for the vectors, and there is no list of the names alone. The scan of the vectors follows the vector on the thread of the embedding and does not wait for the `Instant` list. A pass that ends at `Instant` (by the budget of its class or by `stop_after`), a request that no file can answer, and a search without an index of vectors shall start no embedding. A cancelled or superseded pass shall start none, and drops the vector of a call that already runs (R83). Indexing yields to the embedding and the scan as to the rest of a search. The search by meaning, its time, and the time of the embedding are still reported with `Hybrid`, so the times of the stages can add up to more than the time that passed. The lists, their order, and their events are those of a pass that does one after the other (R37). `Engine::search` and `Engine::search_with` send one list and may keep their order of work. | integration `the_dense_stage_starts_before_the_quick_list_is_sent`; integration `the_quick_list_does_not_wait_for_the_model` (the embedder is held on a barrier); unit `a_pass_that_ends_at_instant_embeds_nothing`; integration `an_early_embedding_changes_no_list`; gates S1, S2 | Implemented (plan `2026-12-25-search-ranking`) |
| SPEC-0002-R83 | (Plan `2026-12-25-search-ranking`, step S6.4) When a session is cancelled or superseded, its worker shall start no further stage, statement, or model call, and shall leave SQLite and the scan of the vectors within the S4 budget (SPEC-0006-R78). A model call that runs ends by itself; its query vector may still enter the cache (R44) and is used for nothing else. A worker that waits for the model shall ask the token when its turn comes and then make no call. From the moment a session is superseded, its worker shall not count for the limit of eight live workers of R34, so replaced searches do not make `start_search` return `SearchBusy`; only a hard limit of 32 live workers of every kind does. The limit of four visible sessions stays. A worker of a session that the caller cancelled counts until it ends, and `Engine::shutdown` still waits for every worker (R48). The engine refuses no request because an equal one runs; the desktop does not start a running search a second time (SPEC-0014-R148). | integration `replaced_searches_do_not_make_the_engine_busy`; unit `live_workers_never_exceed_thirty_two`; integration `a_superseded_search_starts_no_model_call`; gate S4 | Implemented (plan `2026-12-25-search-ranking`) |
