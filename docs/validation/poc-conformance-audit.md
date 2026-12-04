# PoC Conformance Audit

| Field | Value |
|---|---|
| Date | 2026-11-27 |
| Scope | `apps/seeky` 0.1.0 PoC (Rust backend, React UI, Tauri configuration) against the Accepted ADRs, the [implementation plan](../archive/plans/seeky-implementation-plan.md), and [`AGENTS.md`](../../AGENTS.md) engineering rules |
| Method | Code reading; `cargo fmt --check`, `cargo clippy --all-targets`, `cargo test --lib`, `npm run build` on the development workstation (tier T2) |
| Status | Phase 0 pre-flight fixes applied; open deviations tracked below with the work package (WP) that closes each one |

The PoC predates the current ADRs, so deviations are expected. This audit makes
them explicit so that WP-0.2 ("extract crates with no behavior change") freezes
known behavior deliberately, and so the golden test is captured after the
pre-flight bug fixes rather than before.

Maintenance: the commit that closes a deviation (§3) or a finding (§4) updates
its row in the same commit ([`AGENTS.md`](../../AGENTS.md) §4 step 8). In §3,
"Closed by" becomes `**Closed** (WP-x.y)`; in §4, `Open → WP-x.y` becomes
`**Fixed** (WP-x.y)` with the test that proves it. No new rows are added: new
deviations found after Phase 0 go to the plan or a spec. When every row is
closed, the Status field above becomes `Closed`.

## 1. Build health

| Check | Before pre-flight | After pre-flight |
|---|---|---|
| `cargo fmt --check` | Fails (41 hunks) | Passes |
| `cargo clippy --all-targets -- -D warnings` | Does not compile: 1 error (`invalid_regex`) and 11 warnings | Passes, with and without `--features hw-tests` |
| `cargo test --lib` | 8 passed on T2 only: 5 tests need local Gety model files, PDFium, WebGPU, or an Intel NPU and fail elsewhere | Hardware-free by default: 4 passed, 5 ignored |
| `cargo test --lib --features hw-tests -- --test-threads=1` | — | 9 passed on T2 (with local assets) |
| `npm run build` | — | Passes |

## 2. Conforming

- RRF fusion with `k = 60` over lexical, dense, and filename rankings
  ([ADR-0003](../adr/0003-hybrid-retrieval-rrf.md)).
- Live watcher with a 600 ms debounce, per-root pause/resume, and
  size + nanosecond-mtime skipping ([ADR-0005](../adr/0005-incremental-watcher.md)).
- Tauri capabilities limited to `core:default` and `dialog:default`
  ([ADR-0006](../adr/0006-narrow-webview-capabilities.md); CSP is a deviation, §3).
- No sidecar, HTTP server, MCP, or public CLI ([ADR-0008](../adr/0008-no-sidecar-no-http-api.md)).
- MIT license; no account or license key ([ADR-0009](../adr/0009-mit-license.md),
  [ADR-0010](../adr/0010-no-account-no-license-key.md)).
- Rust edition 2024; no HTTP client dependency and no telemetry.

## 3. Known deviations already scheduled in the plan

| Area | Deviation | Rule | Closed by |
|---|---|---|---|
| Structure | Engine logic and Tauri commands live in one crate (`lib.rs`) | [ADR-0015](../adr/0015-engine-first-architecture.md) | **Closed** (WP-0.2): engine code moved to the workspace crates; the Tauri crate only wires commands and events |
| Models | `DIM = 384`, output tensor names, max tokens, and pad id hardcoded; model found by scanning a Gety installation | [ADR-0019](../adr/0019-single-inference-engine.md) | **Closed** (WP-2.1): every value comes from the validated Model Manifest v1; production code has no Gety discovery and loads ORT only by an explicit path (`cargo tree -p seeky-core` is `serde` + `thiserror`; zero `unsafe`/`set_var`/`ai.gety` in `crates/seeky-infer/src`) |
| Runtimes | Two engines: ONNX Runtime and the native OpenVINO API | ADR-0019 | WP-0.6, WP-5.2 |
| Distribution | Runtime, model, and PDFium read from a Gety installation; OpenVINO IR bundled through Git LFS | [ADR-0011](../adr/0011-slim-first-run-provisioning.md), [ADR-0007](../adr/0007-temporary-lfs-model-asset.md) | WP-6.4 (closed: PR #69) |
| Vector search | Exact scan of every vector decoded from SQLite on each query, while holding the database lock | [ADR-0020](../adr/0020-pluggable-index-backends.md) | WP-2.9 |
| Ranking | Chunk-level fusion only: no document layer, dedupe, diversity, or reranking | [ADR-0013](../adr/0013-hierarchical-multilingual-retrieval.md) | Phase 4 |
| Indexing | One pass per file (extract, embed, store); no durable queue or resource governor | [indexing](../architecture/indexing.md) | WP-3.1, WP-3.2 |
| UI | Dark theme only; English strings hardcoded | [ADR-0012](../adr/0012-two-themes-minimal-ui-en-pt.md) | **Closed** (WP-7.1, WP-7.2): en/pt catalogs (`npm run i18n:check`) and light/dark themes following the OS (`native_theme_receives_null_for_system_and_explicit_override`, `npm run theme:check`) |
| Webview | Content Security Policy is `null` | ADR-0006 | WP-7.9 |
| Libraries | `anyhow` in library code; no `tracing` spans | AGENTS.md §6 | **Closed** (WP-0.2): `thiserror` errors in libraries and stage spans without content or paths |

## 4. Findings of this audit

| # | Finding | Rule | Status |
|---|---|---|---|
| A1 | HTML extraction always failed: the script/style pattern used a backreference, which the `regex` crate rejects, so every `.html`/`.htm` file errored | Bug | **Fixed**; test `extracts_html_text_without_scripts_and_styles` added |
| A2 | Auto backend resolved CUDA → NPU → CPU (GPU first) | [ADR-0016](../adr/0016-cpu-first-npu-ready-execution.md) | **Fixed**: Auto is CPU-only until a provider passes parity and is measured faster (A5, A11). NPU runs only when chosen explicitly; CUDA is removed (ADR-0053), and the opt-in WebGPU provider follows the same rule. WP-5.1/WP-5.2 decide when Auto may select the NPU |
| A3 | Tests needing local assets or hardware were not opt-in | AGENTS.md §5 | **Fixed**: `hw-tests` cargo feature |
| A4 | Regexes compiled per file, and per text run in DOCX/PPTX entity decoding | AGENTS.md §6 (hot paths) | **Fixed**: compiled once |
| A5 | Switching backend does not re-embed: CPU uint8, CUDA fp16, and NPU vectors mix in one index with no parity check | ADR-0019 (one vector space; parity) | **Partially fixed** (WP-2.1 + WP-2.4): manifest `parity_group`, parity-on-load with CPU fallback, and write eligibility (`parity_on_load_passes_within_tolerance`, `cpu_parity_failure_refuses_load`, `variant_without_parity_group_cannot_write`), plus the schema's `space_key`/`parity_group` vector-instance fields; vector writes and per-modality instances are WP-2.5/WP-2.13, and generation promotion/GC is WP-3.7 |
| A6 | `start_index` initializes the embedding engine first: without a model nothing is indexed, not even lexically | [ADR-0018](../adr/0018-lexical-first-availability.md) | Closed (WP-3.2, WP-6.3): indexing no longer waits for an embedder; `crates/seeky-engine/tests/indexing_pipeline.rs` runs every case on `common::lexical_engine`, an engine with no ONNX runtime and no model pack, and indexes and searches lexically (`document_change_is_accepted_with_code_indexing_off`, `index_status_matches_job_rows`) |
| A7 | One `Mutex<Engine>` and one `Mutex<Connection>`: query embedding waits for the indexer's per-file embedding call (all chunks of a file), search waits for database writes, and the first search can wait for model load or NPU compilation | AGENTS.md §6 (search never waits for indexing); interference budget S5 | **Partially fixed** (WP-2.1 + WP-2.4): separate query/indexing ORT sessions with independent locks (`query_embed_completes_while_indexing_batch_is_blocked`), and the store's single writer actor with WAL readers and pinned snapshots (`search_completes_while_writer_txn_is_open`); vision sessions are lazy and unloadable and the text path never opens them (WP-2.13); the governor and scheduler are WP-3.1 |
| A8 | `open_local_file` accepted any path from the webview and opened it with the OS default handler (including executables), with CSP `null` | ADR-0006 (narrow webview capabilities) | **Fixed** (WP-0.3): `open_document` resolves an indexed document ID through `Engine::document_path`; unknown and source/unknown types are revealed, never opened. **CSP half closed** (WP-7.9): a strict policy in `tauri.conf.json` (no `unsafe-eval`, no inline script, no remote origin) with config-parsing tests (`csp.test.ts`); the real-webview check is in the WP-7.9 manual matrix |
| A9 | `unsafe { std::env::set_var("PATH", …) }` in `crates/seeky-infer/src/inference.rs` (`prepend_path`), documented with `// SAFETY:` but still unsound in a multithreaded process (SPEC-0001 §5.3) | AGENTS.md §6 | **Fixed** (WP-2.1): `ort::init_from` takes an explicit absolute path, `prepend_path`/`prepare_cuda_paths`/`prepare_openvino_path` and native OpenVINO/CUDA are deleted, and `crates/seeky-infer/src` has zero `unsafe`/`set_var`/`remove_var`; `explicit_ort_path_missing_returns_typed_error` |
| A10 | No `query:`/`passage:` prefixes for an E5-derived model, and no measurement of the choice | [research note](../research/gety/models-and-inference.md) | Closed (WP-2.1, SPEC-0005): prompts are applied per workload from the model manifest (`prompts_applied_by_workload_only`, `crates/seeky-infer/src/embedder.rs`), and the 1.0 default embedder is not E5-derived, so there is no `query:`/`passage:` prefix left to measure. A future model that needs one declares it in its manifest |
| A11 | Silent truncation: the NPU path truncates at 256 tokens while chunks are 1,200 characters, often longer | [inference and models §3](../architecture/inference-and-models.md) | Closed (ADR-0053, SPEC-0005): there is no NPU inference path in 1.0, and truncation now follows the manifest's token limit and shape buckets (`crates/seeky-infer/src/session.rs`) instead of a hidden 256-token cap. Shape buckets for an NPU are WP-5.2, deferred post-1.0 (ADR-0038) |
| A12 | Source code is indexed by default, and a result can be opened with the OS default handler, which executes some source types (`.js`, `.py`, `.bat`) | [ADR-0024](../adr/0024-source-code-indexing-opt-in.md) | Closed (WP-3.4) for the engine half: source files are classified `Code` from SPEC-0008 Appendix A and produce no job, passage, or filename entry while `index.code_indexing` is off (`code_files_are_not_indexed_when_the_setting_is_off`); the user toggle remains WP-7.6. WP-0.3 fixed the open-handler part: source files and unknown types are revealed, never opened (SPEC-0002 R7) |
| A13 | `seeky-infer` loaders preflighted `variants[0]` instead of the requested variant, so an undeployed GPU variant listed first failed a CPU load with `MissingAsset` and hashed files the load never opened | SPEC-0005-R4 | **Fixed** (WP-2.1/WP-2.12): every loader verifies the selected variant immediately before its tokenizer/session, and the OCR loader verifies both selected variants (`loader_verifies_only_the_selected_variant`) |
| A14 | A session that failed after admission was not observable on the `SearchUpdate` channel (D-0103), so the desktop could not show a terminal error | SPEC-0002 v2.1, SPEC-0014-R27 | **Closed** by WP-4.3 and WP-7.3: one typed `SessionMessage::Failed` for the active session (`failed_session_ends_the_channel_with_one_terminal_message`, engine unit + integration; `failed_outcome_maps_to_one_terminal_message`, shell; proptest `lifecycle_interleavings_keep_one_terminal_outcome`), and the desktop keeps the last list with one localized error, a retry, and no raw engine text (`failed_session_keeps_the_last_list_and_offers_retry`, `cancelled_and_superseded_are_not_errors`, `session_error_text_is_never_displayed`; PR #125) |
| A15 | UNC/device roots are accepted and read over SMB; `add_root`/`index_path` do not reject a network prefix | SPEC-0006 (paths), ADR-0006 | **Closed** (WP-8.4 F-1, D-0147, [ADR-0052](../adr/0052-network-roots-are-refused.md)): refused before canonicalizing with `EngineError::NetworkRoot`; `unc_root_is_refused`, `device_root_is_refused`, `index_path_refuses_a_network_root`, `local_root_still_accepted` |
| A16 | `RelPath` is unvalidated, so `..` or an absolute value would join outside the root | SPEC-0006 (paths) | **Closed** (WP-8.4 F-2): `RelPath::is_safe_root_relative` rejects empty, `.`/`..`, leading-separator, backslash, and drive/UNC forms and `ingest_change` refuses them with `IndexerError::InvalidRelPath` (`rel_path_rejects_every_root_escape_form`, `watcher_events_cannot_escape_the_root`) |
| A17 | `Store::open` does not run `PRAGMA quick_check`; the check exists and is tested only in the hardening suite | SPEC-0006 §5.2, WP-8.2 | **Closed** (WP-8.4 F-3): `Store::open` runs `PRAGMA quick_check(1)` on an existing database before schema inspection and maps a non-`ok` result to `StoreError::Corrupt { Database }` (`open_refuses_a_truncated_database`) |

## 5. Implications for Phase 0

- The WP-0.2 golden test is captured on the post-pre-flight code.
- WP-0.2 closes the structure and library findings; the remaining deviations
  stay open on purpose and are closed by the listed work packages, not patched
  in the PoC.
- SPEC-0002 must define file opening by document ID (A8) and must not expose
  raw paths as a command input.
