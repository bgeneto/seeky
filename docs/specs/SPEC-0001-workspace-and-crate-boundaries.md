# SPEC-0001 — Workspace and crate boundaries

| Field | Value |
|---|---|
| Status | Implemented |
| Version | 0.14 (plan `2026-12-27-ocr-page-time-limit`, step S1.1: §5.3), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.13 (plan `2026-12-27-economical-and-full-speed-modes`, 2026-12-27); 0.12 (`main` and the plan `2026-12-25-search-ranking` joined, 2026-12-27; both used some version numbers for different changes, see the changelog); 0.11 (plan `2026-12-25-search-ranking`, step S3.1, [ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md)), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-26, ADR-0029; same-model-family limitation); 0.10 |
| Owner | Maintainer |
| Phase / work packages | Phase 0 — WP-0.1 (boundaries also bind WP-0.2 and WP-0.3) |
| Crates touched | new: `seeky-core`, `seeky-extract`, `seeky-infer`, `seeky-store`, `seeky-search`, `seeky-engine`, `seeky-provision`, `seeky-eval`; renamed: `apps/seeky` → `apps/desktop` |
| Governing docs | [vision](../product/vision.md) §2 (P4, P8); [ADR-0015](../adr/0015-engine-first-architecture.md); [ADR-0008](../adr/0008-no-sidecar-no-http-api.md); [ADR-0019](../adr/0019-single-inference-engine.md); [ADR-0022](../adr/0022-permissive-license-gate.md); [architecture overview](../architecture/overview.md) §2; [AGENTS.md](../../AGENTS.md) §6 |
| Benchmark gates | None. Behavior must not change (guarded by the WP-0.2 golden test, [SPEC-0002](SPEC-0002-engine-api.md) R3) |

## 1. Problem and goal

The PoC is one Tauri crate (`apps/seeky/src-tauri`): commands, watcher,
indexing, inference, storage, and ranking share one crate, so the engine cannot
be built, tested, or benchmarked without the UI
([ADR-0015](../adr/0015-engine-first-architecture.md); audit deviation
"Structure"). Agents also lack review boundaries: any change can touch
anything.

This spec fixes the Cargo workspace that every later work package builds on:
the crates and what each owns, the allowed dependency direction, shared lints,
profiles and toolchain, and the rename of the app to `apps/desktop`. WP-0.1
creates the skeleton and empty crate stubs; WP-0.2 moves PoC code into the
crates along the mapping in §4.5 without changing behavior
([SPEC-0002](SPEC-0002-engine-api.md)).

Done means: `cargo build/test/clippy --workspace` work from the repository
root, the app runs from `apps/desktop` exactly as before, and a forbidden
dependency (for example `tauri` in an engine crate) fails a check instead of
relying on review.

## 2. Scope

- **In:** root virtual workspace; eight engine crate stubs; shared
  `[workspace.package]`, `[workspace.dependencies]`, and `[workspace.lints]`;
  profiles; `rust-toolchain.toml`; `clippy.toml`; the dependency-direction
  rules and their `cargo-deny` bans; the `hw-tests` feature convention; the
  rename `apps/seeky` → `apps/desktop` with every path reference updated; the
  PoC module → crate mapping used by WP-0.2.
- **Out:** moving PoC code (WP-0.2, SPEC-0002); the `Engine` API (SPEC-0002);
  CI jobs beyond keeping the existing `format` job working (WP-0.4 adds clippy,
  tests, `cargo-deny`, the OS matrix); `tools/seeky-bench` (Phase 1, SPEC-0003)
  and `tools/model-export` (WP-0.6); `bench/` (Phase 1).

## 3. Requirements (EARS)

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0001-R1 | The repository root shall contain a virtual Cargo workspace (`resolver = "3"`) whose members are `crates/*` and `apps/desktop/src-tauri`, with one `Cargo.lock` and one `target/` at the root. | inspection; `cargo metadata --no-deps` lists exactly these members | Implemented (WP-0.1) |
| SPEC-0001-R2 | Every member shall inherit `edition`, `rust-version`, `license`, `version`, and `repository` from `[workspace.package]`. | inspection of each `Cargo.toml` | Implemented (WP-0.1) |
| SPEC-0001-R3 | Every external dependency used by more than one member shall be declared once in `[workspace.dependencies]` and referenced with `workspace = true`. | inspection; `cargo tree --workspace --duplicates` shows no duplicate caused by divergent member requirements | Implemented (WP-0.1) |
| SPEC-0001-R4 | The workspace shall contain the crates `seeky-core`, `seeky-extract`, `seeky-infer`, `seeky-store`, `seeky-search`, `seeky-engine`, `seeky-provision`, and `seeky-eval`, each with a crate-level doc comment that states its responsibility as in §4.2. | inspection; `cargo doc --workspace --no-deps` | Implemented (WP-0.1) |
| SPEC-0001-R5 | Every member shall set `[lints] workspace = true`, and `cargo clippy --workspace --all-targets -- -D warnings` shall pass with the lint set in §4.3. | command | Implemented (WP-0.1) |
| SPEC-0001-R6 | If code needs `unsafe`, then it shall carry an item-level `#[allow(unsafe_code)]`, a `// SAFETY:` comment, and an entry in §5.3; no other `unsafe` shall exist. | `grep -rn "allow(unsafe_code)"` matches §5.3 exactly | Implemented (WP-0.1) |
| SPEC-0001-R7 | The repository shall pin the Rust toolchain in `rust-toolchain.toml` (channel `1.99.1`, components `rustfmt` and `clippy`), and CI shall use that file rather than a floating `stable`. | inspection of the file and `.github/workflows/ci.yml` | Implemented (WP-0.1) |
| SPEC-0001-R8 | The root `Cargo.toml` shall define the `release` profile with these values (`codegen-units = 1`, `lto = "off"`, `opt-level = 3`, `panic = "unwind"`, `strip = true`) and a `profiling` profile that inherits `release` with `debug = "line-tables-only"` and `strip = false`. | inspection; `cargo build --profile profiling -p seeky-desktop`; non-test `cargo run --release` gate that installs a deliberately panicking extractor and asserts typed `PanicContained`, plus the release profile inspection (ADR-0032) | Implemented (WP-0.1; R8 amended in v0.3 and v0.10) |
| SPEC-0001-R9 | The app shall move from `apps/seeky` to `apps/desktop` with `git mv`, so that `git log --follow` on a moved file shows its pre-rename history. | `git log --follow apps/desktop/src-tauri/src/lib.rs` | Implemented (WP-0.1) |
| SPEC-0001-R10 | When the app is renamed, the product name (`Seeky`), the bundle identifier (`ai.seeky.desktop`), the version, the release executable name (`seeky`), and the app-data directory (and therefore the existing `seeky.db`) shall stay unchanged. | inspection of `tauri.conf.json` and `Cargo.toml`; manual run: an index built before the rename is listed after it | Implemented (WP-0.1) |
| SPEC-0001-R11 | The workspace shall follow the internal dependency matrix in §4.4, enforced by `cargo-deny` `bans` entries with `wrappers` in `deny.toml`. | `cargo deny check bans` passes; a scratch commit that adds `seeky-store` to `seeky-extract` fails it | Implemented (WP-0.1) |
| SPEC-0001-R12 | No engine crate shall depend, directly or transitively, on `tauri` or any `tauri-*` crate. | `cargo tree --workspace -e normal -i tauri` lists only `seeky-desktop` and Tauri plugins; `cargo deny check bans` | Implemented (WP-0.1) |
| SPEC-0001-R13 | The heavy external dependencies in §4.4 shall be direct dependencies only of their owning crate (for example `rusqlite` only in `seeky-store`, `ort` only in `seeky-infer`). | `cargo deny check bans` | Implemented (WP-0.2) |
| SPEC-0001-R14 | `seeky-core` shall depend only on `serde` and `thiserror` (plus `std`). | inspection of `crates/seeky-core/Cargo.toml` | Implemented (WP-0.1) |
| SPEC-0001-R15 | Every member shall declare a `hw-tests` feature (empty where unused, forwarding to dependencies where they have hardware tests), so that `cargo test --workspace` is hardware-free and `cargo test --workspace --features hw-tests -- --test-threads=1` runs every hardware test. | both commands; ignored-test count without the feature equals the hardware-test count | Implemented (WP-0.1) |
| SPEC-0001-R16 | When the rename lands, every reference to `apps/seeky` (pre-commit hook, CI workflow, `.gitignore`, `.prettierignore`, `AGENTS.md`, `CONTRIBUTING.md`, READMEs, docs) shall point to `apps/desktop`, except historical records (CHANGELOG entries, the conformance audit, `docs/archive/`). | `git grep -n "apps/seeky"` returns only the exceptions; the docs link check passes | Implemented (WP-0.1) |
| SPEC-0001-R17 | When WP-0.1 is complete, the full PoC test suite (9 tests: 4 hardware-free, 5 `hw-tests`) shall pass unchanged from the workspace root, and `npm run build` and `npm run tauri dev` shall work from `apps/desktop`. | commands; `cargo test --workspace` reports 4 passed, 5 ignored | Implemented (WP-0.1) |
| SPEC-0001-R18 | From WP-0.2 on, library crates shall not depend on `anyhow`; only `seeky-desktop` and `tools/*` binaries may. | `cargo tree --workspace -e normal -i anyhow --depth 1` lists no library crate | Implemented (WP-0.2) |

## 4. Interfaces

### 4.1 Root files

```text
Cargo.toml              virtual workspace: members, package, dependencies, lints, profiles
Cargo.lock              single lockfile (moved from apps/seeky/src-tauri)
rust-toolchain.toml     channel = "1.99.1", components = ["rustfmt", "clippy"], profile = "minimal"
clippy.toml             allow-unwrap-in-tests = true, allow-expect-in-tests = true
deny.toml               [bans] for §4.4 (WP-0.4 adds [licenses] and [advisories] and runs it in CI)
rustfmt.toml            unchanged
crates/seeky-*/         Cargo.toml + src/lib.rs
apps/desktop/           renamed from apps/seeky (frontend + src-tauri member)
```

`[workspace.package]`: `version = "0.1.0"`, `edition = "2024"`,
`rust-version = "1.99"`, `license = "MIT"`,
`repository = "https://github.com/bgeneto/seeky"`. The workspace version is the
single product version; `tauri.conf.json` keeps the same value.

### 4.2 Crates and responsibilities

| Crate | Owns | Phase 0 content |
|---|---|---|
| `seeky-core` | Domain types and IDs, configuration types, error types shared across crates, subsystem traits | Stub in WP-0.1; API types from SPEC-0002 in WP-0.2 |
| `seeky-extract` | Format extraction, normalization, language ID, chunking, OCR adapter | Stub; PoC `extract.rs` and `chunk_text` in WP-0.2 |
| `seeky-infer` | ONNX Runtime sessions, execution-provider selection, tokenizers, model discovery/registry, embedder implementations | Stub; PoC `inference.rs` in WP-0.2 |
| `seeky-store` | SQLite schema and migrations, metadata, lexical (FTS5) and filename queries, vector storage | Stub; PoC `db.rs` in WP-0.2 |
| `seeky-search` | Query parsing, candidate generation, fusion, ranking, snippets | Stub; PoC `search.rs` in WP-0.2 |
| `seeky-engine` | `Engine` façade: roots, scanning, watcher, indexing orchestration, health, status | Stub; PoC `indexer.rs` and the non-Tauri parts of `lib.rs` in WP-0.2 |
| `seeky-provision` | Asset manifest, download, verification, asset cache | Empty stub until Phase 6 |
| `seeky-eval` | Datasets, qrels, metrics, statistics, report writer | Empty stub until Phase 1 |
| `seeky-desktop` (`apps/desktop/src-tauri`) | Tauri commands and event forwarding only | Whole PoC in WP-0.1; commands + wiring after WP-0.3 |

The Rust package of the shell is renamed `seeky` → `seeky-desktop`; its
`[[bin]]` stays `seeky` (R10).

### 4.3 Shared lints

```toml
[workspace.lints.rust]
unsafe_code = "deny"            # item-level exemptions only (R6, §5.3)

[workspace.lints.clippy]
# Correctness and hygiene (AGENTS.md §6)
dbg_macro = "deny"
todo = "deny"
unimplemented = "deny"
unwrap_used = "deny"            # tests exempt via clippy.toml
print_stdout = "deny"           # engine code logs through `tracing`
print_stderr = "deny"
# Pedantic subset: cheap, low-noise, performance- or clarity-relevant
cloned_instead_of_copied = "warn"
explicit_iter_loop = "warn"
flat_map_option = "warn"
implicit_clone = "warn"
inefficient_to_string = "warn"
manual_let_else = "warn"
needless_pass_by_value = "warn"
redundant_closure_for_method_calls = "warn"
semicolon_if_nothing_returned = "warn"
uninlined_format_args = "warn"
unnested_or_patterns = "warn"
```

`-D warnings` turns every `warn` into an error in CI. `expect` is allowed only
for invariants that cannot fail on user data (for example compiling a constant
regex); review rejects `expect` on I/O or user input. A binary that must print
(the future `seeky-bench`) allows `print_stdout` at its crate root. Adding a
lint is a normal PR; removing one needs a spec changelog entry.

### 4.4 Dependency matrix

Internal direct dependencies (anything not listed is forbidden):

| Crate | May depend on |
|---|---|
| `seeky-core` | — |
| `seeky-extract` | `seeky-core` |
| `seeky-infer` | `seeky-core` |
| `seeky-store` | `seeky-core` |
| `seeky-search` | `seeky-core`, `seeky-store`, `seeky-infer` |
| `seeky-engine` | `seeky-core`, `seeky-extract`, `seeky-infer`, `seeky-store`, `seeky-search`, `seeky-provision` |
| `seeky-provision` | `seeky-core` |
| `seeky-eval` | `seeky-core` |
| `seeky-desktop` | `seeky-engine` only (the engine re-exports the API types it returns) |
| `tools/seeky-bench` (Phase 1) | `seeky-engine`, `seeky-eval` |

Owners of heavy external dependencies (direct dependency allowed only here):

| Dependency | Owner |
|---|---|
| `tauri`, `tauri-plugin-*` | `seeky-desktop` |
| `rusqlite` | `seeky-store` |
| `ort`, `openvino`, `openvino-sys`, `tokenizers`, `half` | `seeky-infer` |
| `pdfium-render`, `calamine`, `zip` | `seeky-extract` |
| `notify`, `walkdir` | `seeky-engine` |

`deny.toml` expresses both tables as `[[bans.deny]]` entries with `wrappers`
(for example `{ crate = "tauri", wrappers = ["seeky-desktop", <tauri plugins>] }`
and `{ crate = "seeky-store", wrappers = ["seeky-search", "seeky-engine"] }`).
Third-party crates that legitimately depend on an owned crate (for example
`calamine` on `zip`) are added to that entry's `wrappers`.
`walkdir` is not banned, because Tauri's build crates and `notify` depend on
it; its ownership is checked in review.

### 4.5 PoC module → crate mapping (executed by WP-0.2)

| PoC item (`apps/seeky/src-tauri/src/`) | Destination |
|---|---|
| `extract.rs` | `seeky-extract` |
| `indexer.rs`: `chunk_text`, `CHUNK_CHARS`, overlap | `seeky-extract` (chunking) |
| `indexer.rs`: scan, ignore rules, `index_root`, `index_file`, `IndexContext`, progress/summary types | `seeky-engine` (types in `seeky-core`) |
| `inference.rs` (backends, embedding, Gety model/runtime discovery, `available_backends`) | `seeky-infer` (`Backend`, `EngineInfo` in `seeky-core`) |
| `db.rs` | `seeky-store` (`Root`, `Counts`, `DocumentView`, `FileSignature` in `seeky-core`) |
| `search.rs` (RRF fusion, dense scan, snippets) | `seeky-search` (`SearchHit` in `seeky-core`) |
| `lib.rs`: `AppState`, `WatchManager`, watch batching, health, status, backend selection, index orchestration | `seeky-engine` |
| `lib.rs`: `#[tauri::command]` functions, `run()`, event emission, path resolution from Tauri (`app_data_dir`, `resource_dir`) | `seeky-desktop` |
| `tests/fixtures/*` | the crate whose tests use them (`seeky-extract`) |

## 5. Behavior details

### 5.1 WP-0.1 sequence

1. Add the root `Cargo.toml`, `rust-toolchain.toml`, `clippy.toml`, and the
   eight stub crates; make `apps/seeky/src-tauri` a member; move `Cargo.lock`
   and the `[profile.*]` sections to the root (Cargo ignores member profiles).
2. `git mv apps/seeky apps/desktop`; rename the package to `seeky-desktop`
   with `[[bin]] name = "seeky"`; update every path reference (R16), including
   `RUST_MANIFEST` and `WEB_DIR` in `.githooks/pre-commit` and the CI workflow
   (which then runs `cargo fmt --all --check` from the root).
3. Add `deny.toml` `[bans]`; fix any lint the new set raises in the PoC code
   with behavior-preserving changes only.
4. Run every check in §6; capture nothing else (the golden snapshot belongs to
   WP-0.2).

### 5.2 Feature flags

`hw-tests` is the only cross-crate feature in Phase 0. A crate's feature
forwards to the crates whose hardware tests it runs (for example
`seeky-engine/hw-tests = ["seeky-infer/hw-tests", "seeky-extract/hw-tests"]`).
The shell keeps no hardware tests after WP-0.2.

`measurement-variables` (v0.11) lets a release build read the environment
variables of measurements, such as `SEEKY_CHUNK_PROFILE`. Only `seeky-bench`
turns it on, and `seeky-engine` forwards it to `seeky-core`, which reads these
variables for all crates. The released program neither reads them nor contains
their names (SPEC-0015-R30).

### 5.3 Audited `unsafe`

| Location (after WP-0.2) | Code | Justification | Removal |
|---|---|---|---|
| `crates/seeky-infer/src/inference.rs`, runtime library path setup (`prepend_path`, reached from PoC `prepare_cuda_paths` and `prepare_openvino_path`) | `std::env::set_var("PATH", …)` | Needed for the PoC to locate CUDA/OpenVINO libraries from a Gety installation (both gone: the OpenVINO path left with WP-6.4 and the CUDA path with ADR-0053). `set_var` is unsound if another thread reads the environment concurrently; the `// SAFETY:` comment must state this residual risk (audit A9) | WP-2.1 loads provider libraries by explicit path and deletes this code (done) |
| `tools/seeky-bench/src/perf/platform.rs`, Windows `current_rss_bytes`, `total_memory_bytes`, `process_affinity` (WP-1.6), `process_cpu_ms`, and `processor_busy_seconds` (plan `2026-12-27-economical-and-full-speed-modes`, S2.4) | `K32GetProcessMemoryInfo`, `GlobalMemoryStatusEx`, `GetProcessAffinityMask`, `GetProcessTimes`, and `NtQuerySystemInformation(SystemProcessorPerformanceInformation)` through `windows-sys` | SPEC-0003 R27/R28 need process RSS, installed memory, and the pinned CPU set on Windows, and `modes` and `idle` the processor time, of the process and of each logical processor; each call writes only into a live, zero-initialized local whose size it is given, on the always-valid current-process pseudo-handle. Internal tool, never shipped | None planned; remove if a reviewed process-metrics crate replaces it |
| `crates/seeky-engine/src/indexing/energy.rs`, Windows `platform::read` and its `extern` declaration (WP-8.5) | `GetSystemPowerStatus` (kernel32) through a hand-written `#[repr(C)]` `SYSTEM_POWER_STATUS` and an `unsafe extern "system"` block, without a new dependency | SPEC-0007-R5 and §5.8 need the AC/battery state on Windows; the call writes only into a live, zero-initialised local with the documented layout, takes no handle, and keeps no pointer. Every other platform and a failed call report `Unknown` (behaves as AC) | Replace with `windows-sys` when a dependency change is reviewed, or a reviewed power crate |
| `apps/desktop/src-tauri/src/file_icon/windows.rs` and `macos.rs`, the OS file-type icon providers (WP-7.13, SPEC-0014-R88/R92) | Windows: `CoInitializeEx`, `SHGetFileInfoW` with `SHGFI_USEFILEATTRIBUTES`, `SHGetImageList`/`IImageList::GetIcon`, `GetIconInfo`, `GetObjectW`, `GetDIBits`, `GetDC`/`ReleaseDC`, `DestroyIcon`, `DeleteObject` through `windows` 0.62; macOS: `NSBitmapImageRep` allocation, the `NSDeviceRGBColorSpace` static, and `representationUsingType:properties:` through objc2 | SPEC-0014-R88 needs the icon the OS shows for a file type. Each call takes the type alone (no file is opened), writes only into live locals whose sizes it is given, and every handle is owned by a guard that releases it on every path; `windows_icon_lookup_releases_its_handles` counts GDI and USER objects across repeated lookups, and `unsafe_is_confined_to_the_file_icon_module` keeps `unsafe` out of the rest of the shell | None planned |
| `apps/desktop/src-tauri/src/system_info.rs`, Windows `windows_memory::read` and its `extern` declaration (WP-8.6, SPEC-0017-R7) | `GlobalMemoryStatusEx` (kernel32) through a hand-written `#[repr(C)]` `MemoryStatusEx` and an `unsafe extern "system"` block, without a new dependency | SPEC-0017-R7 needs total and available physical RAM on Windows; the call writes only into a live, zero-initialised local with the documented layout and its size in `dwLength`, takes no handle, and keeps no pointer | Replace with a reviewed system-info crate or `windows` feature if one is adopted |
| `crates/seeky-engine/src/extraction.rs`, Windows `windows_rss::resident_bytes`, `windows_rss::host_memory_bytes`, `windows_trim::trim_process_memory`, and Linux glibc `malloc_trim` (WP-8.6, ADR-0071, SPEC-0017-R10 / SPEC-0007-R31/R50) | Windows: `GetCurrentProcess`, `K32GetProcessMemoryInfo`, `GlobalMemoryStatusEx`, and `SetProcessWorkingSetSizeEx` (kernel32) through hand-written `#[repr(C)]` structs and `unsafe extern "system"`; Linux glibc: `malloc_trim(0)` via `unsafe extern "C"` — zero new crate dependencies | SPEC-0017-R10 (`index.summary` `rss_mb`) and SPEC-0007-R31/R50 need process RSS, host total/available physical RAM for the dynamic memory ceiling, and Stage 2/3 working-set/heap trimming. `GetCurrentProcess` returns an always-valid pseudo-handle; `K32GetProcessMemoryInfo` and `GlobalMemoryStatusEx` write only into live, zero-initialised locals given their exact byte sizes; `SetProcessWorkingSetSizeEx(h, usize::MAX, usize::MAX, 0)` and `malloc_trim(0)` take no pointers and return unused pages to the OS | Replace with a reviewed process-metrics crate if one is adopted |
| `crates/seeky-store/src/mmap.rs`, `Mmap::map` of an immutable external vector component (ADR-0067, SPEC-0006-R43) | `memmap2::Mmap::map` over a read-only file handle | The dense backend must scan a contiguous, file-backed vector snapshot without copying it into private heap (R1/R2/R3, ADR-0064). The wrapper accepts only an already-open read-only file, validates the requested length against the file metadata and the component header before exposing a slice, keeps the map immutable for its whole lifetime, and maps no file a writer can mutate in place (snapshots are versioned and published by rename). A mapped file truncated or mutated by an outside process is not a contract the OS can prevent; every length check and typed decode runs before a slice is formed | None planned; `memmap2` is a direct `seeky-store` dependency under `deny.toml` |
| `crates/seeky-store/src/page_check.rs`, `drop_modules` (ADR-0096, SPEC-0006-R61) | `sqlite3_drop_modules` through `rusqlite::ffi`, without a new dependency | The page check must skip the FTS5 integrity method, and `rusqlite` has no safe wrapper for the call. It takes the handle of a live, borrowed, read-only connection and a null keep-list (the documented "keep none" form), before any virtual table of that connection is used | When `rusqlite` wraps the call, or SQLite can exclude virtual tables from `quick_check` |
| `crates/seeky-store/src/evidence.rs`, the scoring function inside FTS5 (ADR-0109, SPEC-0006-R73) | `fts5_api::xCreateFunction` and the calls of `Fts5ExtensionApi`, through `rusqlite::ffi`; the pointers (`fts5_api_ptr` and the state of a query) are bound with the feature `pointer` of `rusqlite`, without a new dependency | The forms of a word can only be counted as one word while FTS5 reads their places, and `rusqlite` has no safe wrapper for a function of FTS5. | When `rusqlite` wraps functions of FTS5 |
| `crates/seeky-infer/src/cpu/topology.rs`, Windows `cpu_set_bytes` (plan `2026-12-27-economical-and-full-speed-modes`, S2.1) | `GetSystemCpuSetInformation` through `windows` 0.62, already a dependency | The speed modes need to know which cores are efficient ones, and `std` counts only logical processors. The call writes only into a live, aligned buffer whose length it is given, and keeps no pointer; a safe parser reads the bytes and stops at an entry that does not fit. Every failure gives an unknown processor | When `std` or a reviewed crate gives the efficiency class of each core |
| `crates/seeky-infer/src/cpu/place.rs`, Windows `place_current_thread` and `current_thread_core`, and the test helper `settings_of_this_thread` (same plan, S2.3) | `GetCurrentThread`, `SetThreadInformation(ThreadPowerThrottling)`, `SetThreadPriority`, `SetThreadSelectedCpuSets`, and `GetCurrentProcessorNumberEx` through `windows` 0.62; the test helper also reads back `GetThreadPriority` and `GetThreadSelectedCpuSets` | Only a thread itself can tell Windows that it wants to save energy or to be fast. Every call works on the pseudo-handle of the calling thread, which is always valid and is not closed, reads or writes only live locals whose size it is given, and keeps no pointer. A refused call changes nothing but the place of the work | When a reviewed crate wraps the quality of service of a thread |
| `crates/seeky-extract/src/ocr/pdfium_draw.rs`, the document of an OCR pass (plan `2026-12-27-ocr-page-time-limit`, SPEC-0009-R18) | The functions of PDFium that open a document from a reader, count its pages, load a page and ask for its size, make a bitmap, draw the page into it in slices (`FPDF_RenderPageBitmap_Start`, `FPDF_RenderPage_Continue`, `FPDF_RenderPage_Close`), draw the fields of a form, and close each of these, through the bindings of `pdfium-render`; two callbacks, one that reads a block of the file and one that asks for a pause; the reading of the bytes of the bitmap; a zeroed struct for the form; and the values that PDFium keeps a pointer to, put on the heap and freed by the module | The safe interface of the binding draws a page in one call that cannot be ended, and keeps its handles to itself. Each handle has one owner in the module and is closed once, in the order that PDFium asks for; the callbacks get a pointer to a value that the same owner keeps in place, and they do not panic; every call takes the lock of the binding | Remove when `pdfium-render` offers a drawing that can pause |

### 5.4 What does not change

Rust source behavior, the SQLite schema, the Tauri configuration other than
paths, the React UI, the model resource location relative to the shell crate,
and the Git LFS tracking of `model.bin` (moved with `git mv`).

## 6. Acceptance

### 6.1 Tests

No new behavior, so no new unit tests. The existing tests are the guard:

| Check | Requirement IDs |
|---|---|
| `cargo test --workspace` → 4 passed, 5 ignored | R1, R15, R17 |
| `cargo test --workspace --features hw-tests -- --test-threads=1` → 9 passed (T2 with local assets) | R15, R17 |
| `cargo clippy --workspace --all-targets -- -D warnings`, also with `--features hw-tests` | R5, R6 |
| `cargo fmt --all --check`; `npm run format:check` and `npm run build` in `apps/desktop` | R16, R17 |
| `cargo deny check bans`, plus one deliberate violation on a scratch branch that must fail | R11, R12, R13 |

### 6.2 Benchmark gates

None: no runtime behavior changes. Indexing and search timings are not
measured in Phase 0 beyond the golden test.

### 6.3 Inspection

- Each `Cargo.toml` inherits package fields and lints (R2, R5).
- `git grep -n "apps/seeky"` returns only historical records (R16).
- `git log --follow` shows pre-rename history (R9).
- The app opens an index created before the rename (R10).
- `cargo tree` confirms R12, R14, R18.

## 7. Risks and open questions

| # | Item | Decides | When | Blocking |
|---|---|---|---|---|
| 1 | `panic = "abort"` prevents in-process panic isolation of extractors (WP-3.5 needs `catch_unwind`, which requires `panic = "unwind"`, or a worker process). **Resolved by [ADR-0032](../adr/0032-release-builds-unwind-for-extraction-isolation.md): the release profile moves to `panic = "unwind"` (SPEC-0001 v0.3); the worker transport remains the fallback** | Maintainer, with WP-3.5 | Phase 3 | Yes |
| 2 | Toolchain bump policy: proposal is a deliberate PR per stable minor release, with all checks green | Maintainer | Before WP-0.4 | No |
| 3 | The pedantic lint subset may surface many findings in PoC code; WP-0.1 fixes them only where the fix is mechanical, otherwise a lint moves to a follow-up with a changelog entry here | Implementer | WP-0.1 | No |
| 4 | Tauri build tooling and the root `target/`: `tauri dev/build` must resolve the workspace target directory; verified by R17 | Implementer | WP-0.1 | No |

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.1 | 2026-11-27 | Initial draft |
| 0.1 | 2026-11-27 | Accepted by the maintainer |
| 0.1 | 2026-11-27 | WP-0.1 implemented R1–R12 and R14–R17. §4.4: `walkdir` ownership is checked in review instead of `cargo-deny` (Tauri build crates depend on it). R13 stays open until the shell drops the PoC's heavy dependencies |
| 0.1 | 2026-11-27 | WP-0.2 implemented R13 and R18; §5.3 names `crates/seeky-infer/src/inference.rs` as the audited unsafe location. All requirements are implemented |
| 0.2 | 2026-11-27 | §5.3 adds the `tools/seeky-bench/src/perf/platform.rs` windows-sys exemption (WP-1.6, maintainer-approved) |
| 0.3 | 2026-11-29 | R8: release `panic` moves from `abort` to `unwind` per [ADR-0032](../adr/0032-release-builds-unwind-for-extraction-isolation.md); the other profile values are unchanged, the Verification cell names the non-test release gate, and §7 open question 1 is resolved |
| 0.4 | 2026-12-01 | §5.3 adds the `crates/seeky-engine/src/indexing/energy.rs` `GetSystemPowerStatus` exemption (WP-8.5); no requirement text changes |
| 0.5 | 2026-12-02 | §5.3 adds the `apps/desktop/src-tauri/src/file_icon/` OS file-type icon exemption (WP-7.13, SPEC-0014-R92, which requires and bounds it); no requirement text changes |
| 0.6 | 2026-12-03 | §5.3 adds the `apps/desktop/src-tauri/src/system_info.rs` (`GlobalMemoryStatusEx`) and `crates/seeky-engine/src/extraction.rs` (`K32GetProcessMemoryInfo`) exemptions (WP-8.6, SPEC-0017-R7/R10); no requirement text changes |
| 0.7 | 2026-12-05 | §5.3 adds the `crates/seeky-store/src/mmap.rs` read-only `memmap2` exemption (ADR-0067, SPEC-0006-R43); `memmap2` and `zstd` are `seeky-store`-owned dependencies in `deny.toml`. No requirement text changes |
| 0.8 | 2026-12-05 | §5.3 extends the `crates/seeky-engine/src/extraction.rs` exemption to cover `GlobalMemoryStatusEx`, `SetProcessWorkingSetSizeEx` (Windows), and glibc `malloc_trim(0)` (Linux) for ADR-0071 dynamic host-RAM ceilings and Stage 2/3 memory trimming; no new crate dependency and no requirement text changes |
| 0.9 | 2026-12-23 | §5.3 adds `crates/seeky-store/src/page_check.rs`, one `sqlite3_drop_modules` call (ADR-0096, plan `2026-12-22-large-index-responsiveness`). Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029) |
| 0.10 | 2026-12-26 | R8: release `lto` moves from `true` to `"off"` per [ADR-0108](../adr/0108-release-builds-without-lto.md); the other profile values are unchanged. Accepted (maintainer directive, 2026-12-26) |
| 0.14 | 2026-12-27 | §5.3 adds `crates/seeky-extract/src/ocr/pdfium_draw.rs`, which draws a page in slices so that it can be ended ([ADR-0128](../adr/0128-a-scanned-page-has-its-own-time-limit.md), plan `2026-12-27-ocr-page-time-limit`). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
| 0.13 | 2026-12-27 | §5.3 adds `crates/seeky-infer/src/cpu/topology.rs` and `crates/seeky-infer/src/cpu/place.rs`, which read the kinds of cores and place the calling thread, and extends the entry of `tools/seeky-bench/src/perf/platform.rs` (plan `2026-12-27-economical-and-full-speed-modes`, S2.1, S2.3, and S2.4); no requirement text changes. Accepted with the plan, whose step S2.3 names these entries (maintainer, 2026-12-27) |
| 0.12 | 2026-12-27 | `main` and the plan `2026-12-25-search-ranking` are joined. Both had a version 0.11 |
| 0.11 | 2026-12-26 | §5.3 adds `crates/seeky-store/src/evidence.rs`, the scoring function inside FTS5 ([ADR-0109](../adr/0109-the-words-of-a-query-are-read-once.md), plan `2026-12-25-search-ranking`), from step S4.2 on |
| 0.11 | 2026-12-26 | §5.2 adds the feature `measurement-variables` (plan `2026-12-25-spec-promised-tests`, S4.4); no requirement text changes. Accepted with the plan (maintainer directive, 2026-12-26) |
