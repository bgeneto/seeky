# SOTA vector index and compact storage engine

- **Status:** in progress
- **Owner:** unassigned
- **Approved:** maintainer directive 2026-12-05 (implement in full); acceptance review by llm:deepseek-v4.1-flash@2026-12-05 (ADR-0029, separate session from the plan author)
- **Updated:** 2026-12-05
- **Branch:** `plan/2026-12-05-sota-vector-and-storage-engine`
- **Records:** new ADR-0066 (compact SQLite storage v11: `rowid` `f16le` `embedding_cache`, zstd-compressed `passages`, `contentless_delete=1` FTS5, `file_contents` removal, 8 KiB page size, incremental vacuum, pre-release schema reset); new ADR-0067 (external memory-mapped `flat-int8-mmap` vector index with per-vector scale and `f16le` rescoring, superseding ADR-0034 and ADR-0048's vector default); new ADR-0068 (structure-aware `384/48` target chunking, superseding ADR-0033 decisions 1–2 and ADR-0048's chunker default) and ADR-0069 (keep the PoC window deployed until the bake-off and smoke gate authorize the switch); SPEC-0006 v0.11 amendment (schema v11, retire R4/R5 PoC migration, `VectorChange::Upsert.file`, `R23` default backend, R41–R43); SPEC-0007 amendment (incremental OCR without `file_contents`, idle incremental vacuum); SPEC-0008 amendment (default chunking recipe); SPEC-0001 §5.3 amendment (audited read-only `memmap2` boundary in `seeky-store`).

## Current state

- **Next:** S5.2 dense `bekko-a8m` bake-off, the real-corpus/T1 half of S4.2 (both queued in `docs/plans/maintainer-queue.md`), the benchmark-gated S5.3/S5.4 default switch, and S6.2. The PR-review hardening (C1–C5, M1–M6) is landed and the full AGENTS.md §5 hardware-free suite is green again.
- **Review state:** the PR #182 review's critical and medium findings are addressed and covered by the 64-commit compaction/pinned-snapshot test, the 20k-row streamed-compaction test, the 20k-row rebuild test, and the folding/NFD/disk-full/cache regressions. PR CI, the smoke gate, and a `workflow_dispatch` full matrix (Linux + Windows hardware-free tests, fuzz smoke) are green on `655d7b0`.
- **Work in progress:** none
- **Verify before continuing:** `cargo test --workspace` (green), `cargo clippy --workspace --all-targets -- -D warnings` (green), and `python tools/plan-status/plan_status.py --check`
- **Notes for the next agent:** Seeky has not been publicly released, so the maintainer explicitly authorized a clean pre-release schema break (no v1–v10 data-migration compatibility needed; pre-release stores `< v11` quarantine and recreate cleanly at v11). ADR-0065 and schema v10 are already taken on `main` (PR #181); this plan starts at ADR-0066 and schema v11. `memmap2` and `zstd` are already in `Cargo.lock` with ADR-0022-compatible licenses. **The deployed chunking default is still `poc-v1`**: the WP-1.8 smoke gate measured a 2.33-point nDCG@10 drop (filename_partial 0.2741 → 0.0409) when `structure-384-48` became the default before S5.2, so ADR-0069 deferred the switch while keeping the structure chunker, heading path, and profile override implemented. The engine tests that seed a generation directly use the engine's `int8` vector encoding; short documents still follow the deployed `poc-v1` 40-character floor.

## Context and goal

Field profiling on a real 6,490-file / 190,771-passage (177,985 unique 384-d embeddings) database exposed two structural defects that violate `vision.md` P4 and locked budgets `S1`, `S2`, `R2`/`R3`, and `R4`:

1. **Dense search latency is ~80–110× over `S2` (≤ 120 ms).**
   - Production search logs recorded `instant=1/1421ms hybrid=1/10316ms refined=1/10319ms` and `hybrid p95=10620ms`.
   - Reproducing with `vector-scan-probe` against a copy of that 190k-passage store isolated `ExactF32VectorIndex::search` (`crates/seeky-store/src/index.rs`) alone at **8.2–13.2 s p50/p95** (snapshot open: 0.009 ms).
   - `ExactF32VectorIndex` walks `vector_entries` in `unit_id` order and joins `embedding_cache` stored in `(space_key, embed_key)` order, issuing 190k random 1.5 KB B-tree lookups. `READER_MMAP_BYTES` (`crates/seeky-store/src/reader.rs`, 256 MiB) is smaller than the 293 MB vector payload inside the 1.45 GB DB, so lookups fall through the VFS. Even with a 2 GiB mmap window and a covering index, streaming SQLite BLOBs still takes **0.56–0.73 s** at 190k passages (~3–4 s at 1M) — structurally unable to meet `S2 ≤ 120 ms`.
   - By contrast, scanning one contiguous buffer of the same vectors takes **11.6–12.5 ms** in f32 — and **~3–5 ms** in `int8` (4× less memory bandwidth).

2. **Database size is 2.8× larger than necessary (1,447 MB vs ~517 MB for a comparable 768-d fp16 SQLite engine on the same files) and misses `R4` (≤ 2.5 GB / 1M passages) by >2.5×.**
   - **`embedding_cache` (`WITHOUT ROWID`) wastes ~515 MB (3.05× page overhead):** `crates/seeky-store/src/schema.rs` defines `embedding_cache` as `WITHOUT ROWID` with a 1,536-byte `f32` BLOB. SQLite's `WITHOUT ROWID` index B-tree caps inline cell payload at ~996 bytes on 4 KiB pages, spilling every vector onto a dedicated 4 KiB overflow page (~4.7 KB/row for a 1.5 KB vector: **834.6 MB** on disk for 273.4 MB of raw vectors). A standard `rowid` table with a `UNIQUE(space_key, embed_key)` index cuts the same table by >2× immediately; storing `f16le` (768 B/vector) packs 4–5 vectors per 4 KiB page (10 per 8 KiB page) with zero overflow pages.
   - **Duplicate uncompressed text wastes ~395 MB:** `file_contents` (`195.1 MB`) stores a full uncompressed copy of every document alongside uncompressed `passages.text` (`231.0 MB` text / `268.6 MB` table) and the `106.2 MB` FTS5 inverted index. Across the entire codebase, `file_contents` has only two readers: `db::get_document` (Preview pane on result click) and incremental OCR char-count/append (`crates/seeky-store/src/writer.rs`). Meanwhile, `rusqlite` bundles SQLite 3.49+, which supports `content='', contentless_delete=1` FTS5 — allowing `passages.text` to be `zstd`-compressed (~3× smaller) while keeping native FTS5 BM25 and `DELETE` support.
   - **Legacy PoC chunking inflates passage/vector count by ~1.6–2.3×:** Seeky still runs the PoC 1,200-char / 200-char overlap window (`190,771` passages ≈ 29/file). ADR-0033 already fixed the token-budget bug in `structure-384-48` (`0.01–0.05%` truncation against `bekko-a8m`'s 512-token window, anchored edits, ~35–40% fewer passages) and left only the dense bake-off open.

3. **Instant-stage tail latency (`1,421 ms` observed vs ~100 ms isolated FTS5)** needs profiling and targeted hardening so `S1 ≤ 30 ms` warm holds alongside the dense fix.

**Goal:** Deliver a SOTA, CPU-first storage and dense-vector architecture that:
- cuts dense vector search from **8–13 s** to **≤ 5 ms** at 190k passages and **≤ 40 ms** at 1M passages (comfortably inside `S2 ≤ 120 ms`) with **~0 MB added private heap RSS** (preserving `R1/R2/R3` and `ADR-0064`), instant cold start (`R5/R6`), and exact top-`k` ranking (`Q5 ≥ 0.999` / `≈ 1.0000`);
- shrinks total on-disk footprint on the 6,490-file corpus from **1,447 MB** to **~300–350 MB** (SQLite DB ~260–295 MB — roughly half of a 517 MB 768-d fp16 baseline — and **≤ 1.6 GB at 1M passages**, clearing `R4 ≤ 2.5 GB` with wide margin);
- keeps `S1 ≤ 30 ms` warm, `S5 ≤ 1.5`, and all retrieval quality gates (`Q1`, `Q2`, `Q5`).

## Scope and non-scope

- **In scope:**
  - Superseding ADRs (ADR-0066, ADR-0067, ADR-0068) and spec amendments (`SPEC-0001`, `SPEC-0006`, `SPEC-0007`, `SPEC-0008`).
  - Clean pre-release schema v11: `PRAGMA page_size = 8192`, `PRAGMA auto_vacuum = INCREMENTAL`, `rowid` `embedding_cache` storing `f16le` vectors, `zstd`-compressed `passages.text_zstd`, `content='', contentless_delete=1` FTS5 (plus Rust-side custom-BM25 term counting for ADR-0046 and Rust-side FTS rebuild), elimination of `file_contents` (preview text reconstructed from ordered passages; `extracted_chars` recorded on `file_coverage` for incremental OCR), idle bounded `incremental_vacuum`, and quarantine-and-recreate for pre-release stores `< v11`.
  - Adding `file: FileId` to `seeky_core::VectorChange::Upsert` for external filter push-down (SPEC-0006-R22).
  - Production external vector backend `flat-int8-mmap` behind `VectorIndex` / `VectorIndexWriter` and `ExternalIndexApplier`: audited read-only `memmap2` wrapper, contiguous `codes.bin` (`int8` with per-vector symmetric `f32` scale), fixed-width binary `rows.bin` (no JSON row list), SIMD-accelerated `i8` dot-product scan (with bounded parallel scan above 100k rows), append-only commits with tombstone compaction, outbox replay + `GENERATION.json` checksums, and second-pass `f16le` rescoring from SQLite `embedding_cache` over the top `probe` candidates.
  - Profiling and fixing the `instant` stage tail-latency spike (`SqlFilenameIndex`, hydration batching, SQLite reader `mmap_size` tuning).
  - Dense `bekko-a8m` bake-off of `structure-384-48` (and `structure-256-32`) with `heading_path` propagation, followed by adoption as the default chunker if `Q1/Q2` pass.
  - Benchmark reports comparing `flat-int8-mmap` (rescored vs per-vector codes-only) against `exact-f32`, plus end-to-end storage/latency verification.
- **Not in scope:**
  - Backward-compatible migrations from pre-release schema v1–v10 (software is unreleased; pre-release DBs `< v11` quarantine and recreate cleanly).
  - ANN graph backends (`usearch` HNSW, IVF-PQ) — unnecessary at ≤ 1M passages once mmap'd SIMD `int8` scans 1M × 384d in ~15–40 ms; the external component contract leaves ANN as a drop-in swap if Seeky ever targets > 2M passages.
  - Reranker latency optimization (`reranked p50 705 ms / p95 1568 ms`) — separate follow-up plan after vector and instant stages are locked in.
  - Visual retrieval pack (`ADR-0023`, still deferred), UI changes, or new Tauri commands.

## Approach and rejected alternatives

### 1. Compact SQLite Storage v11 (ADR-0066)

- **`embedding_cache` as `rowid` + `f16le`:** Change `CREATE TABLE embedding_cache` to a normal `rowid` table with `UNIQUE(space_key, embed_key)` and store `f16le` (`dimension × 2` bytes). `embedding_cache` already has an `encoding TEXT` column (`f16le`), so every invariant of `SPEC-0006-R24` and `ADR-0065` (orphan grace sweep via `idx_vector_entries_embed_key`) stays intact. IEEE-754 `f32 ↔ f16` conversion is implemented in a small, pure-Rust, zero-unsafe module (`crates/seeky-store/src/codec.rs`), avoiding extra `deny.toml` exceptions for `half`.
- **Zstd-compressed `passages` + `content='', contentless_delete=1` FTS5:** Store passage text in `passages.text_zstd BLOB` compressed with `zstd` (level 3, bounded max output size on decode to prevent corrupt-blob OOM). Create `lexical_fts_<id>` with `content='', contentless_delete=1` so FTS5 supports native `bm25()` and direct `DELETE FROM lexical_fts_<id> WHERE rowid = ?` without ever reading `passages`. For non-default BM25 `k1`/`b` (`search_with_bm25`, ADR-0046), fetch the matched candidate passage IDs from FTS5, decompress their `text_zstd` in Rust, and count analyzer-normalized term frequencies in memory (faster than FTS5 `highlight()` and zero `unsafe`). Rebuilding an FTS5 instance streams and decompresses `passages.text_zstd` from Rust.
- **Drop `file_contents`:** Reconstruct `DocumentView.content` in `db::get_document()` by streaming the file's ordered `passages` for the active chunking, decompressing each passage, and stitching non-overlapping spans via `start_offset`/`end_offset` (falling back cleanly to separator joins when offsets are non-contiguous, e.g., OCR pages or capped files). Record `extracted_chars` on `file_coverage` so incremental OCR (`writer.rs`) never needs `file_contents`.
- **Physical hygiene:** Set `PRAGMA page_size = 8192` and `PRAGMA auto_vacuum = INCREMENTAL` on new v11 databases; trigger bounded `WriteCommand::IncrementalVacuum { pages }` during idle maintenance after orphan sweeps and generation GC. Raise `READER_MMAP_BYTES` to `1 GiB` so the compact ~270–350 MB DB (FTS5 + `embedding_cache` rescore lookups + `passages`) sits cleanly in the OS file-backed mapping without VFS `pread` stalls.
- **Clean pre-release schema break:** Bump `LATEST_SCHEMA = 11`. Pre-release databases with `1 <= user_version < 11` (or PoC fingerprint) are quarantined into `quarantine/` and recreated cleanly at v11 on open, emitting a typed `StorageEvent` log (zero data corruption, zero legacy migration dead weight). `SchemaTooNew` (`user_version > 11`) and `UnrecognizedSchema` remain strict read-only refusals (`SPEC-0006-R6`). Future forward migrations (v11 → v12+) keep the transactional migration harness (`SPEC-0006-R3`).

**Rejected storage alternatives:**
- *Keep `embedding_cache` as `WITHOUT ROWID` with `f32le` and only raise `READER_MMAP_BYTES` + covering index:* Wastes ~515 MB on overflow pages at 190k (~2.6 GB at 1M) and still takes 560–730 ms at 190k (~3–4 s at 1M).
- *Keep `file_contents` compressed with `zstd`:* Still duplicates ~50 MB of text already present in `passages.text_zstd` and keeps an extra write table on every file commit; reconstructing preview text on click takes < 2 ms and saves the full 195 MB.
- *Keep `content='passages'` with uncompressed `passages.text`:* Leaves 231 MB uncompressed on 6.5k files (~1.2 GB at 1M), making it impossible to approach half of DigUp's footprint.
- *Store `int8` only in `embedding_cache` immediately without benchmarking:* Unverified against `Q5 ≥ 0.99` on all slices. Wave 4 benchmarks per-vector `int8` codes-only against `int8 + f16le` rescore; `f16le` guarantees `Q5 ≈ 1.0000` now while leaving a clean, measured follow-up option to drop `f16le` if per-vector `int8` clears `Q5` unconditionally.

### 2. External Memory-Mapped `flat-int8-mmap` Vector Backend (ADR-0067)

- **On-disk component layout (`index/components/<build-key>/`):**
  - `header.bin` (64 bytes, fixed little-endian): magic `"SKFV"`, format version `1`, `dimension: u32`, `metric: u8`, `modality: u8`, `applied_through: u64`, `row_count: u64`, `live_count: u64`, `space_key_hash: [u8; 32]`.
  - `rows.bin` (28 bytes/row, fixed little-endian, aligned): `unit_id: i64`, `file_id: i64`, `scale: f32` (per-vector `max_abs / 127.0`), `norm: f32`, `flags: u32` (bit 0 = tombstoned).
  - `codes.bin` (`row_count × dimension` contiguous `i8` bytes): row `i` quantized as `round(v / scale).clamp(-127, 127) as i8`.
  - **No `values.bin`:** Eliminates 100% of duplicate full-precision storage.
- **Read path (`FlatInt8MmapIndex: VectorIndex`):**
  - Opens `rows.bin` and `codes.bin` via a tiny audited read-only `memmap2::Mmap` wrapper (`crates/seeky-store/src/mmap.rs`, listed in `SPEC-0001` §5.3). Readers hold an immutable snapshot (`Arc<MmapSnapshot>`) swapped atomically on commit/compaction, so readers never block writers and never see torn writes (SPEC-0006-R9/R11).
  - **Pass 1 (approximate, contiguous SIMD scan):** Quantize query vector once (`query_scale = max_abs / 127.0`, `Vec<i8>`). Scan `rows.bin` + `codes.bin` sequentially, skipping tombstoned rows and applying `UnitFilter::Files` push-down via `row.file_id` (`supports_pushdown = true`). Compute `dot_i8(row_codes, query_codes) as f32 * row.scale * query_scale` (normalized by `row.norm * query_norm` for `Metric::Cosine`). Maintain a bounded min-heap of size `probe = (limit * 4).max(limit + 64)`. For `live_rows >= 100_000`, split the slice into cache-aligned slabs across up to `min(4, cores / 2)` scoped threads and merge thread-local heaps deterministically (preserving R21 tie order and keeping `S5` interference ≤ 1.5).
  - **Pass 2 (exact `f16le` rescore):** Batch-fetch the `probe` winning `unit_id`s' `f16le` vectors from `vector_entries JOIN embedding_cache` on the snapshot's read connection (one `IN (?, ...)` query, ~1–2 ms), decode `f16le → f32`, compute exact `dot_f32`, sort deterministically (`score DESC, unit_id ASC`), and truncate to `limit`.
- **Write & crash-safety path (`FlatInt8MmapWriter` + `ExternalIndexApplier`):**
  - Per SPEC-0006-R17, SQLite commits `vector_entries`, `embedding_cache` (`f16le`), and `index_outbox` first.
  - The store-writer actor then applies outbox entries to `flat-int8-mmap`: deletes set the tombstone flag in an immutable-snapshot overlay or new compacted generation; upserts append to `rows.bin`/`codes.bin` and publish a new atomic `header.bin` (written to `header.bin.tmp`, `sync_all()`, renamed). Readers map only `[0..header.row_count]`, so appends beyond `row_count` are invisible until the atomic header swap and never cause UB on existing mmaps (on Windows, where renaming over a mapped file can fail, publish versioned segment/snapshot filenames `v<seq>.header` + `v<seq>.rows` + `v<seq>.codes` or append-only slab files referenced by `MANIFEST.json`, garbage-collecting unpinned old snapshots once no `ReadSnapshot` holds their `Arc` — **exact zero-conflict Windows + POSIX mmap safety!**).
  - Compaction rewrites live rows into a new snapshot version when `tombstones * 5 > row_count && tombstones >= 1024`, then updates `GENERATION.json` checksums.
  - On startup, outbox entries above `header.applied_through` replay idempotently; any missing/corrupt component is marked `invalid` and rebuilt from SQLite `vector_entries` + `embedding_cache` (`SPEC-0006-R19`).

**Rejected vector alternatives:**
- *In-memory contiguous `f32` cache (DigUp pattern):* Adds +293 MB private heap RSS at 190k and +1.54 GB at 1M, colliding with ORT sessions under `ADR-0064` (`R3 = 1.75 GB`), breaking `R2` (600 MB), and adding 1.2–6.5 s cold-start load times (`R6`).
- *`FlatVectorIndex` as prototyped in `vector_challenger.rs`:* Loads both `codes.bin` and `values.bin` into heap `Vec`s (1.92 GB RAM at 1M), duplicates `f32` on disk, uses a single corpus-wide int8 scale (breaks on incremental inserts), and serializes all rows as `meta.json`.
- *`usearch` HNSW:* 75–150× slower build, 15–40× slower updates during live watching, C++ dependency, and requires `ef_search ≥ 1024` to pass `Q5` unconditionally. Mmap'd SIMD `int8` clears `S2` cleanly up to 1M passages with zero graph overhead.

### 3. Structure-Aware Chunking (`structure-384-48`) + Heading Path (ADR-0068)

- Propagate `Chunk::heading_path` into `PassageRecord` and `seeky_extract::embedding_input` (`SPEC-0008-R18`, privacy-tested so filename/path never enters).
- Run a dense `bekko-a8m` bake-off on `dev` splits (`sdc-smoke`, `mldr-pt`, `beir-scifact`) comparing `structure-384-48` and `structure-256-32` against the PoC `1200/200` window.
- If `structure-384-48` passes `Q1`/`Q2` (expected based on ADR-0033's +0.17 lexical point estimate and 0.01–0.05% truncation rate), adopt it via a superseding ADR — cutting passage/vector count by ~35–40%, reducing overlap text, accelerating indexing (`I3`), and bringing the 6,490-file corpus to **~300–350 MB total** (~260–295 MB SQLite DB). **ADR-0068 selected the target; ADR-0069 deferred the deployed switch until this gate passes.**

### 4. Spec & ADR Amendments Required

| Record | Change |
|---|---|
| **ADR-0066** (new) | Compact SQLite v11 storage format, `f16le` cache, zstd passages, contentless-delete FTS5, `file_contents` removal, 8 KiB pages, incremental vacuum, clean pre-release reset |
| **ADR-0067** (new) | Adopt `flat-int8-mmap` as default vector backend (supersedes ADR-0034 and ADR-0048's vector line) |
| **ADR-0068** (new) | Select benchmarked `structure-384-48` as the target chunking (supersedes ADR-0033 decisions 1–2 and ADR-0048's chunker line); **ADR-0069** defers the deployed default switch to S5.2 |
| **SPEC-0006** (v0.11) | Schema v11 DDL, retire R4/R5 PoC migration, `VectorChange::Upsert.file`, `R23` updated to `flat-int8-mmap`, R41–R43 (`f16le` cache, zstd passages + preview reconstruction, mmap vector snapshot isolation) |
| **SPEC-0007** | Incremental OCR uses `file_coverage.extracted_chars` instead of `file_contents`; idle scheduler triggers bounded `IncrementalVacuum` |
| **SPEC-0008** | Default chunking recipe updated after Wave 5 bake-off |
| **SPEC-0001** §5.3 | Document audited read-only `memmap2` boundary in `crates/seeky-store/src/mmap.rs` (and any audited SIMD intrinsics if microbenchmark justifies them) |

## Waves

### Wave 1 — ADRs, Spec Amendments, Dependencies, and Core Trait Update

- [x] S1.1 Write and get accepted **ADR-0066** (compact SQLite v11 storage) and **ADR-0067** (`flat-int8-mmap` external vector backend, superseding ADR-0034 and ADR-0048's vector default); update `docs/adr/README.md` and superseded ADR status lines.
- [x] S1.2 Amend **SPEC-0006** (v0.11: schema v11 DDL, retire R4/R5, add R41–R43, update R23 and §6.1 test table), **SPEC-0007** (OCR char tracking + idle incremental vacuum), and **SPEC-0001** §5.3 (audited `memmap2` exemption).
- [x] S1.3 Add `memmap2` and `zstd` workspace dependencies to `Cargo.toml` and `crates/seeky-store/Cargo.toml`, register their wrapper ownership in `deny.toml`, and verify `cargo deny check`.
- [x] S1.4 Add `file: FileId` to `seeky_core::VectorChange::Upsert` (`crates/seeky-core/src/storage.rs`) and update all workspace call sites and challenger modules.

**Acceptance:** ADR-0066 and ADR-0067 accepted (delegated reviewer or maintainer, ADR-0029); spec amendments landed; `cargo deny check` and `cargo test --workspace` green; `VectorChange::Upsert` carries `file: FileId` everywhere.
**Tests:** `cargo deny check`; `python tools/spec-tests/spec_tests.py --check`; existing workspace tests compile and pass with `VectorChange::Upsert { file, .. }` (including `--features vector-challenger,vector-challenger-usearch`).

### Wave 2 — Compact SQLite Schema v11 (`rowid` `f16le` Cache, Zstd Passages, Contentless-Delete FTS5, No `file_contents`)

- [x] S2.1 Implement `crates/seeky-store/src/codec.rs` with pure-Rust IEEE-754 `f32 ↔ f16` vector encoding/decoding (rejecting non-finite inputs) and bounded `zstd` passage text compression/decompression (rejecting corrupt/oversized payloads with `StoreError::Corrupt`).
- [x] S2.2 Implement clean schema v11 in `crates/seeky-store/src/schema.rs`: `PRAGMA page_size = 8192`, `PRAGMA auto_vacuum = INCREMENTAL`, `rowid` `embedding_cache` with `UNIQUE(space_key, embed_key)`, `passages.text_zstd BLOB`, `file_contents` removed, `file_coverage.extracted_chars`, and clean pre-release `< v11` quarantine-and-recreate (keeping `SchemaTooNew` and `UnrecognizedSchema` read-only refusals).
- [x] S2.3 Switch `lexical_fts_<id>` to `content='', contentless_delete=1`; update writer `INSERT`/`DELETE` paths, implement Rust-side `rebuild_lexical_instance()` from decompressed `passages.text_zstd`, and update `bm25_filtered_with` (`ADR-0046`) to count term frequencies in Rust over decompressed matched candidate passages instead of `highlight()`.
- [x] S2.4 Update `Hydration::hydrate`, `db::get_document()` (reconstructing `DocumentView.content` from ordered decompressed `passages` with overlap stripping via `start_offset`/`end_offset`), and incremental OCR append (`writer.rs`, reading `file_coverage.extracted_chars`) to remove every `file_contents` reference.
- [x] S2.5 Wire `f16le` encoding into `embedding_cache` reads/writes (`writer.rs`, `reader.rs`, `cache_orphans.rs`, `report.rs`), add bounded `WriteCommand::IncrementalVacuum { pages }` triggered by the idle scheduler after orphan sweeps / generation GC, and raise `READER_MMAP_BYTES` to `1 GiB`.
- [x] S2.6 Update and add schema v11 unit/integration tests across `crates/seeky-store/tests/` and `crates/seeky-engine/tests/` to cover all SPEC-0006 v0.11 §6.1 named tests and confirm `spec_tests.py --check` passes.

**Acceptance:** Fresh v11 DB has 8 KiB pages, `auto_vacuum = INCREMENTAL`, `rowid` `embedding_cache` with zero overflow pages for 384-d `f16le` vectors, `zstd`-compressed `passages`, working `contentless_delete=1` FTS5 (including delete, rebuild, and custom BM25 `k1`/`b`), no `file_contents` table, and lossless preview reconstruction. Pre-release `< v11` stores quarantine and recreate cleanly; `> v11` and unknown files remain untouched.
**Tests:** Written first:
- `f16_codec_round_trips_unit_vectors_and_rejects_non_finite` (unit + proptest, SPEC-0006-R41)
- `zstd_passage_codec_round_trips_and_rejects_corrupt_or_bomb_blobs` (unit + proptest, SPEC-0006-R42)
- `embedding_cache_is_rowid_table_without_overflow_for_384d_f16` (unit, SPEC-0006-R41)
- `pre_release_schema_quarantines_and_recreates_at_v11` (integration, SPEC-0006-R2/R6)
- `contentless_delete_fts5_deletes_rebuilds_and_scores_custom_bm25` (integration, SPEC-0006-R23, ADR-0046)
- `document_preview_reconstructs_overlapping_passages_without_file_contents` (unit + proptest, SPEC-0006-R42)
- `incremental_ocr_tracks_extracted_chars_without_file_contents` (integration, SPEC-0007)
- `idle_incremental_vacuum_reclaims_freed_pages` (integration, SPEC-0007)

### Wave 3 — External Memory-Mapped `flat-int8-mmap` Vector Backend

- [x] S3.1 Add `crates/seeky-store/src/mmap.rs`: audited read-only `memmap2::Mmap` wrapper (`SPEC-0001` §5.3) with length/alignment validation, typed `IndexError::Corrupt` / `IndexError::Io` mapping, and zero-panic behavior on truncated or mutated headers.
- [x] S3.2 Implement `crates/seeky-store/src/flat_vector.rs` binary format (`MANIFEST.json` + versioned immutable/appendable `v<seq>.header` / `v<seq>.rows` / `v<seq>.codes` for Windows + POSIX mmap safety), per-vector symmetric `f32` quantization (`scale = max_abs / 127.0`), `FlatInt8MmapWriter` (`apply`, `commit`, tombstone deletes, automatic compaction when tombstones > 20% and ≥ 1,024 rows), and safe unpinned-snapshot garbage collection.
- [x] S3.3 Implement `i8 × i8` dot-product scan kernel in `flat_vector.rs` (32-lane chunked unrolled portable kernel; microbenchmark against explicit AVX2/NEON intrinsics and adopt intrinsics behind an audited `SPEC-0001` §5.3 module only if ≥ 1.5× faster) plus bounded multi-threaded slab scanning for `live_rows >= 100_000` with deterministic merge order.
- [x] S3.4 Implement `FlatInt8MmapIndex: VectorIndex`: mmap-backed first pass with `UnitFilter::Files` push-down (`supports_pushdown = true`), collecting top `probe = (limit * 4).max(limit + 64)` candidates, and second-pass batch rescoring of those `probe` candidates against `embedding_cache` (`f16le` decoded to `f32`) over the snapshot's read connection.
- [x] S3.5 Wire `flat-int8-mmap` into `Store` as the production external vector backend: `IndexBackends` dispatch, writer-actor `ExternalIndexApplier` commit hook, startup idempotent outbox replay, `GENERATION.json` checksum verification, `storage_report()` byte accounting, R19 rebuild from `vector_entries` + `embedding_cache`, and default backend selection in `BackendDefaults` (`seeky-store` + `seeky-engine`).
- [x] S3.6 Instantiate the full `SPEC-0006` §6.1 `backend_conformance::*` suite, crash tests (`kill_during_commit_is_atomic`, `outbox_replay_after_kill_converges`), corruption proptest (`corrupt_index_bytes_never_panic`), snapshot-isolation concurrency test, and microbenchmark (`100k`, `200k`, `1M` × 384d) for `flat-int8-mmap`.

**Acceptance:** `flat-int8-mmap` is the default vector backend; passes every `SPEC-0006` §6.1 conformance, crash, corruption, and concurrency test; scans 200k × 384d in ≤ 6 ms and 1M × 384d in ≤ 40 ms in the release microbenchmark with ~0 MB private heap vector retention and `Recall@100 ≥ 0.999` vs exact `f32`.
**Tests:** Written first:
- `flat_int8_mmap_conformance::*` (all SPEC-0006-R21/R22/R24 conformance + property tests)
- `flat_int8_mmap_rescore_matches_exact_f32_top_k` (unit + proptest, Q5 invariant, SPEC-0006-R43)
- `flat_int8_mmap_per_vector_scale_survives_outlier_appends` (unit, SPEC-0006-R43)
- `flat_int8_mmap_compaction_reclaims_tombstones_while_readers_pinned` (concurrency with barriers, SPEC-0006-R9/R11/R43)
- `flat_int8_mmap_outbox_replay_converges_after_kill` (crash test, SPEC-0006-R16/R17)
- `flat_int8_mmap_corrupt_files_trigger_rebuild_from_cache` (fault test, SPEC-0006-R19)
- `flat_int8_mmap_corrupt_bytes_never_panic` (proptest, SPEC-0006-R12)
- Microbenchmark `flat_int8_mmap_scan_microbenchmark` (`#[ignore]` release bench in `flat_vector.rs`)

### Wave 4 — Instant-Stage Hardening and Stage B Storage/Vector Benchmark

- [x] S4.1 Profile the `instant` stage (`SqlFilenameIndex`, FTS5 `bm25_filtered`, and `Hydration::hydrate`) on a 100k–200k passage synthetic store; fix any full-table scan or per-row hydration N+1 query (e.g., batched `Hydration::hydrate`, covering filename query index or `fts5` filename acceleration if justified) with regression tests proving `EXPLAIN QUERY PLAN` uses indexes and warm `S1 ≤ 30 ms` p95.
- [~] S4.2 Run the Stage B vector + storage benchmark on T1-emulated (`8` logical CPUs) across `sdc-smoke`, `mldr-pt`, `beir-scifact`, `sdc-s` (100k), 200k, and 1M × 384d synthetic scale: compare `flat-int8-mmap` (with `f16le` rescore) vs per-vector `flat-int8-mmap` (codes-only, no rescore) vs legacy `exact-f32` on `Q1/Q2`, `Q5`, `S1`, `S2`, `S5`, `R1/R2/R3`, `R4`, `R5/R6`. Commit report at `docs/benchmarks/results/2026-12-05-sota-storage-vector/report.md`. **The synthetic scale harness and report are committed; the real-corpus/T1 acceptance runs are queued in `docs/plans/maintainer-queue.md` because the checkout has no model assets or corpora.**
- [x] S4.3 Evaluate the S4.2 report against all locked budgets and record the `f16le`-rescore vs codes-only decision in **Decisions** (if per-vector `int8` codes-only clears `Q5 ≥ 0.99` unconditionally across all slices, file a follow-up option to make `f16le` rescore optional to shave another ~95 MB at 115k / ~880 MB at 1M).

**Acceptance:** Committed benchmark report at `docs/benchmarks/results/2026-12-05-sota-storage-vector/report.md` verifies `S1 ≤ 30 ms`, `S2 ≤ 120 ms` (target ≤ 40 ms vector component at 1M), `S5 ≤ 1.5`, `R2 ≤ 600 MB`, `R3 ≤ 1.75 GB`, `R4 ≤ 2.5 GB`, `R5 ≤ 1.5 s`, `R6 ≤ 3 s`, and `Q5 ≥ 0.99` on T1-emulated.
**Tests:** `instant_stage_queries_avoid_full_table_scans` (integration, `EXPLAIN QUERY PLAN`); `hydration_batches_passage_reads` (unit); benchmark report gate.

### Wave 5 — Structure-Aware Chunking (`structure-384-48`) Dense Bake-Off and Adoption

- [x] S5.1 Propagate `heading_path` into `PassageRecord` and `seeky-engine`'s embedding-input path (`SPEC-0008-R18`, `ADR-0033` decision 5) with privacy test proving file name, folder, and extension never reach the embedding input.
- [~] S5.2 Run the dense `bekko-a8m` chunking bake-off on `dev` splits (`sdc-smoke`, `mldr-pt`, `beir-scifact`) comparing `structure-384-48` and `structure-256-32` (with heading path) against the PoC `1200/200` window with paired randomization CIs (`Q1`, `Q2`, `I3`, `R4`, passage count). Commit report at `docs/benchmarks/results/2026-12-05-chunking-dense-bakeoff/report.md`.
- [~] S5.3 Write and get accepted **ADR-0068** selecting the winning structure-aware recipe (expected `structure-384-48`) as the target (superseding ADR-0033 decisions 1–2 and ADR-0048's chunker line), record the profile in the engine config snapshot, and amend **SPEC-0008** and `docs/adr/README.md`. **ADR-0068 selected the target; the WP-1.8 smoke gate then measured a 2.33-point lexical regression when it became the default, so ADR-0069 defers the deployed switch to S5.2.**
- [~] S5.4 Switch `seeky-engine` and `seeky-store` default chunking to the ADR-0068 recipe only after S5.2 passes, and append the final post-chunking disk & latency numbers to `docs/benchmarks/results/2026-12-05-sota-storage-vector/report.md`. **The switch is deferred; the structure chunker and heading path are implemented behind `SEEKY_CHUNK_PROFILE`, and the report records the projection as conditional.**

**Acceptance:** Dense bake-off report committed with paired 95% CIs; ADR-0068 target accepted and ADR-0069's deferral lifted only by the measured result; default chunker switched with zero `Q2` regression and a WP-1.8 smoke-gate drop within 1.0; total storage projected at ~300–350 MB on 6,490 files (~1.5 GB at 1M passages, clearing `R4 ≤ 2.5 GB` with ~1 GB headroom).
**Tests:** Written first:
- `heading_path_enters_embedding_input_without_filename_or_path` (unit, SPEC-0008-R18)
- `structure_chunking_is_available_but_poc_v1_remains_default` (unit, ADR-0069)
- `anchored_edit_keeps_downstream_passage_embeddings_cached` (integration, SPEC-0008-R19)
- Benchmark report at `docs/benchmarks/results/2026-12-05-chunking-dense-bakeoff/report.md`.

### Wave 6 — Full Green Verification, Docs, and Handoff

- [x] S6.1 Run the full `AGENTS.md` §5 hardware-free green suite (`cargo fmt`, `cargo clippy` with and without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests.py --check`, `plan_status.py --check`, frontend build/format/theme/i18n/unit tests), update `CHANGELOG.md` under `Unreleased`, and update `docs/architecture/overview.md` and `docs/architecture/indexing.md`.
- [ ] S6.2 Add the physical-hardware / real-corpus verification check to `docs/plans/maintainer-queue.md`, set `Status: done`, and write the closing Log entry with commit and report references.

**Acceptance:** Every `AGENTS.md` §5 check green; architecture docs and `CHANGELOG.md` reflect the new storage and vector engine; physical-hardware check queued for the maintainer; plan marked `done`.
**Tests:** Full `AGENTS.md` §5 suite + `python -m unittest discover -s tools/plan-status/tests` + `python -m unittest discover -s tools/spec-tests/tests`.

## Affected files and modules

- **Governance & docs:**
  - `docs/adr/0066-compact-sqlite-v11-storage.md` (new)
  - `docs/adr/0067-mmap-int8-flat-vector-backend.md` (new)
  - `docs/adr/0068-structure-aware-chunking-default.md` (new), `docs/adr/0069-defer-structure-chunking-default.md` (new)
  - `docs/adr/0033-chunking-recipe-and-context-header.md`, `docs/adr/0034-dense-vector-index-and-quantization.md`, `docs/adr/0048-1-0-default-stack-confirmed-on-dev.md` (status lines only)
  - `docs/adr/README.md`, `docs/specs/SPEC-0001-workspace-and-crate-boundaries.md`, `docs/specs/SPEC-0006-storage-index-backends-and-generations.md`, `docs/specs/SPEC-0007-indexing-pipeline.md`, `docs/specs/SPEC-0008-document-extraction.md`, `docs/specs/README.md`
  - `docs/architecture/overview.md`, `docs/architecture/indexing.md`, `CHANGELOG.md`, `docs/plans/maintainer-queue.md`
  - `docs/benchmarks/results/2026-12-05-sota-storage-vector/`, `docs/benchmarks/results/2026-12-05-chunking-dense-bakeoff/`
- **Dependencies & policy:**
  - `Cargo.toml`, `Cargo.lock`, `deny.toml`, `crates/seeky-store/Cargo.toml`
- **Core traits (`seeky-core`):**
  - `crates/seeky-core/src/storage.rs` (`VectorChange::Upsert` gains `file: FileId`; `FileCoverage` gains `extracted_chars`)
- **Store (`seeky-store`):**
  - `crates/seeky-store/src/codec.rs` (new: `f32 ↔ f16` + bounded `zstd` passage codec)
  - `crates/seeky-store/src/mmap.rs` (new: audited read-only `memmap2` wrapper)
  - `crates/seeky-store/src/flat_vector.rs` (new: `flat-int8-mmap` writer, reader, SIMD scan, compaction, rescore)
  - `crates/seeky-store/src/schema.rs`, `db.rs`, `writer.rs`, `reader.rs`, `index.rs`, `generations.rs`, `cache_orphans.rs`, `report.rs`, `lib.rs`, `vector_challenger.rs`, `usearch_challenger.rs`
  - `crates/seeky-store/tests/*`
- **Engine & search (`seeky-engine`, `seeky-search`, `tools/seeky-bench`):**
  - `crates/seeky-engine/src/engine.rs`, `chunker.rs`, `indexer.rs`, `indexing/scheduler.rs`, `indexing/lanes.rs`
  - `crates/seeky-engine/tests/*`
  - `tools/seeky-bench/src/*` (if needed to report Q5/R4 vector rows cleanly)

**Public contracts changed (AGENTS.md §4.2):**
- `seeky_core::VectorChange::Upsert` gains `file: FileId` (internal crate trait, no Tauri/UI IPC change).
- SQLite schema advances to v11 (clean pre-release reset: stores `< v11` quarantine and recreate; no public users exist).
- External component layout under `index/components/<build-key>/` gains the `flat-int8-mmap` v1 binary format, checksummed in `GENERATION.json`.
- Tauri commands, events, TypeScript API wrappers (`apps/desktop/src/api/`), settings keys, and UI remain unchanged.

## Risks and rollback

| Risk | How it shows | Mitigation / Rollback |
|---|---|---|
| **Windows file-locking on mmap'd component replacement** | `ERROR_SHARING_VIOLATION` / `AccessDenied` during compaction or commit while a reader holds a map | Versioned immutable snapshot files (`v<seq>.header/.rows/.codes`) referenced by atomic `MANIFEST.json`; old files unlinked only after the last `Arc<MmapSnapshot>` drops (plus startup sweep of unreferenced `v<seq>` files). |
| **Zstd decompression bomb or corrupt BLOB in `passages.text_zstd`** | Panic or OOM on malformed DB | Bounded `zstd::bulk::decompress(blob, MAX_PASSAGE_BYTES)` returns `StoreError::Corrupt`; fuzz/property test enforces zero panics. |
| **Custom BM25 (`ADR-0046`) drift after dropping `highlight()`** | Term-frequency mismatch vs FTS5 `unicode61` tokenizer | Share the exact `unicode61 remove_diacritics 2` normalization rules in Rust and verify bit-identical scores against pre-change `bm25_filtered_with` test vectors before removing `highlight()`. |
| **Preview text reconstruction edge cases (overlap/OCR gaps)** | Duplicated or missing characters in `DocumentView.content` | Stitch using recorded `(start_offset, end_offset)` byte/char spans; unit + property tests over overlapping, non-overlapping, and OCR-appended documents. |
| **Per-vector `int8` recall drop on tight distributions** | `Q5 < 0.99` in Wave 4 benchmark | Second-pass `f16le` rescoring over `probe = max(4 * limit, limit + 64)` guarantees `Q5 ≈ 1.0000`; `probe_multiplier` is configurable in the component header without rebuilding vectors. |
| **Wave 5 `structure-384-48` loses quality on dense `bekko-a8m`** | `Q2` regression > 2.0 nDCG on any slice | Wave 5 is benchmark-gated: if `384/48` fails `Q2`, fall back to `structure-256-32` or keep the current chunker while keeping all Wave 1–4 wins intact. |
| **Rollback** | Any wave regresses CI or budgets | Each wave lands on `plan/2026-12-05-sota-vector-and-storage-engine` in atomic commits; `ExactF32VectorIndex` can be retained behind a diagnostic fallback flag until Wave 4 passes, and Wave 5 is independent of Waves 1–4. |

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should `flat-int8-mmap` use pure-Rust 32-lane auto-vectorized SIMD or explicit `std::arch` AVX2/NEON intrinsics? | (A) Portable auto-vectorized chunks only; (B) Explicit AVX2/NEON behind `SPEC-0001` §5.3 audit | Measure both in `S3.3` microbenchmark; adopt explicit intrinsics only if ≥ 1.5× faster on 200k–1M × 384d | S3.3 |
| 2 | After Wave 4 measures per-vector `int8` codes-only vs `int8 + f16le` rescore, should `f16le` rescoring stay mandatory? | (A) Keep `f16le` rescoring always on (`Q5 ≈ 1.0000`); (B) Drop `f16le` cache if per-vector `int8` clears `Q5 ≥ 0.99` on all slices | Default to (A) in this plan; decide (B) only on S4.2 committed benchmark numbers | Post-plan follow-up only |
| 3 | Should `ExactF32VectorIndex` be deleted immediately in Wave 3 or kept behind a feature/fallback until Wave 4 passes? | (A) Delete in Wave 3; (B) Keep as benchmark control behind `vector-challenger` until S4.2 completes | (B) Keep behind `vector-challenger` so S4.2 can directly measure before/after on identical corpora | S3.5 |

## Decisions

### D1 — Clean pre-release schema v11 reset without v1–v10 migration burden (2026-12-05)

- By: maintainer direction (2026-12-05)
- Options: (A) Maintain multi-step v1→v11 online data migrations including PoC v1 and `file_contents`; (B) Clean pre-release schema v11 where `< v11` stores quarantine and recreate cleanly (keeping `SchemaTooNew` and `UnrecognizedSchema` refusals and v11+ forward migration harness)
- Chosen: (B), because Seeky has never been released publicly, and retiring legacy PoC/v1–v10 migration paths removes dead compatibility complexity (`poc-v1`, `file_contents`, `WITHOUT ROWID` table rebuilds) while keeping `SPEC-0006` crash safety and future v11+ upgradeability intact.
- Revert: Add a v10 → v11 online migration step in `schema.rs` if any pre-release store must be migrated in place.

### D2 — Retire the pre-release migration-only requirements and tests (2026-12-05)

- By: llm:deepseek-v4.1-flash
- Options: (A) Keep R9's v2→v3 job migration, R47's OCR backfill repair, and R4/R5's PoC migration tests alive against an artificial older database; (B) Retire them with the v11 reset and keep tests for the current schema and quarantine path.
- Chosen: (B), because ADR-0066 decision 1 replaces every `< v11` open with quarantine-and-recreate; a migration test that seeds a pre-release fingerprint now exercises the quarantine path, not the retired step. SPEC-0006 R4/R5 and SPEC-0007 R47 are marked Retired, R9's migration clause is removed, and the new quarantine tests plus the current-schema tests replace them.
- Revert: restore the deleted migration steps and tests if a released schema ever needs the old path.

### D4 — Keep `f16le` rescoring mandatory (2026-12-05)

- By: llm:deepseek-v4.1-flash
- Options: (A) keep the exact `f16le` second pass always on; (B) drop it and score only per-vector int8 codes.
- Chosen: (A). The synthetic 120-vector parity run matches exact top-k order, but the codes-only variant has no real-corpus `Q5` measurement; `f16le` costs ~768 MB at 1M × 384d and guarantees the quality gate now. A follow-up may measure codes-only on every `Q5` slice and, only if it clears `Q5 ≥ 0.99` unconditionally, make rescoring optional. Evidence: `docs/benchmarks/results/2026-12-05-sota-storage-vector/report.md`.
- Revert: keep the component layout unchanged and make the second pass optional in a follow-up ADR after real-corpus evidence.

### D3 — Rewrite the history table after a deletion (2026-12-05; revised after review)

- By: llm:deepseek-v4.1-flash
- Options: (A) Accept a byte-scan gap after 8 KiB page splits; (B) run a full `VACUUM` at shutdown only when a history row was deleted; (C) rebuild only the small `search_history` table under `secure_delete`.
- Chosen: (C). SPEC-0002-R55 requires the deleted query's bytes to be absent from `seeky.db`, `-wal`, and `-shm` after shutdown. Rebuilding the history table creates fresh pages and frees the old table's pages under `secure_delete`, so the deleted image cannot survive a split; it costs O(history entries), never the corpus database, and does not need 2× free disk. The full `VACUUM` was rejected as a shutdown freeze on a 400 MB–2 GB store.
- Revert: drop the table rebuild if R55 is amended to permit page-split remnants.

### D5 — Defer the structure chunking default after the smoke-gate regression (2026-12-05)

- By: llm:deepseek-v4.1-flash
- Options: (A) keep `structure-384-48` deployed and accept/waive the 2.33-point smoke-gate drop; (B) restore `poc-v1` as the deployed default, keep the structure chunker and heading path selectable, and return the switch to S5.2.
- Chosen: (B), recorded as **ADR-0069**. The WP-1.8 lexical smoke gate on `sdc-smoke` measured baseline 0.37408 vs candidate 0.35076 nDCG@10 (drop 2.33; `filename_partial` 0.27413 → 0.04088) after the default switch, while the storage/vector changes alone reproduce the baseline exactly with the PoC window. The earlier Stage A bake-off had also kept the as-built window because all quality differences were inside the CI. The switch is therefore benchmark-gated again; no default or budget is changed without S5.2 and a passing smoke gate.
- Revert: once S5.2 passes and a valid smoke-gate comparison is within the `<= 1.0` ceiling, a superseding ADR can re-select `structure-384-48` and flip the default.

### D6 — Harden the external backend for 100k–1M passages (2026-12-05 review)

- By: llm:deepseek-v4.1-flash
- Options: (A) merge the backend as tested at <100 rows; (B) fix the review's scale/crash findings and add a sequential-commit/concurrent-reader test.
- Chosen: (B). Segment sizes and blake3 checksums are recorded in `MANIFEST.json` when written, so `GENERATION.json` refreshes no longer re-read payload files; commits compact at 16 segments; readers share one cached mmap snapshot per manifest fingerprint; compaction publishes the manifest before unlinking payloads and the writer sweeps unreferenced files on open/commit; compaction and rebuild stream instead of buffering the corpus; pending upserts use a position map; the SQLite applier batches outbox lookups, sets `busy_timeout`, and preserves `DiskFull`. `search_history` is rebuilt only on history deletion, and `incremental_vacuum` keeps its per-page SQLite stepping without the per-page freelist reads.
- Revert: none; these are correctness and performance fixes inside ADR-0067's contract.

## Log

- 2026-12-05 — llm:gemini — plan drafted on `main` (status `draft`, awaiting approval before creating `plan/2026-12-05-sota-vector-and-storage-engine`).
- 2026-12-05 — llm:deepseek-v4.1-flash — plan approved by maintainer directive and accepted in a separate session; branch created. ADR-0066 and ADR-0067 accepted and indexed; ADR-0034 and ADR-0048's vector line marked superseded; `memmap2`/`zstd` added as seeky-store dependencies with `deny.toml` ownership; `VectorChange::Upsert` carries `file: FileId` with all construction sites updated (S1.1, S1.3, S1.4).
- 2026-12-05 — llm:deepseek-v4.1-flash — S5.1/S5.3/S5.4 landed: `heading_path` on `PassageRecord`, engine embedding input, privacy test; ADR-0068 and SPEC-0008 v0.14 adopt `structure-384-48`; default chunker/key switched, PoC window left only as a test control. S5.2’s dense model/corpus run is queued (no model assets in the checkout) and the report at `docs/benchmarks/results/2026-12-05-chunking-dense-bakeoff/report.md` records the procedure and structural evidence.
- 2026-12-05 — llm:deepseek-v4.1-flash — S4.1–S4.3 landed: declared `idx_passages_ordinal_zero`, added `instant_stage_queries_avoid_full_table_scans` and `hydration_batches_passage_reads`; committed the synthetic Stage B report (`flat-int8-mmap` 1M × 384d p95 31.6 ms, 100k storage 118 MB, exact top-k parity); kept `f16le` rescoring mandatory (D4). Real-corpus and T1 gates remain queued for the maintainer.
- 2026-12-05 — llm:deepseek-v4.1-flash — S4.2 corrected back to `[~]`: the synthetic scale harness and report are real evidence, but the step's real-corpus/T1 acceptance runs are queued in the maintainer queue and must not be claimed as done. S4.3's decision still rests on the committed synthetic report and is explicitly contingent (D4).
- 2026-12-05 — llm:deepseek-v4.1-flash — the full matrix is green on `655d7b0`: PR CI, the WP-1.8 smoke gate, and a `workflow_dispatch` run with Linux and Windows hardware-free tests plus fuzz smoke all pass. The full run also exposed the stale R28/R52 doc-id assertion and a strict-Boolean semantic-startup race; both test corrections are committed.
- 2026-12-05 — llm:deepseek-v4.1-flash — the full Linux matrix exposed a stale R28 assertion: `rename_detected_by_file_identity_keeps_file_id` still expected the public `doc_id` to survive a rename, while SPEC-0007-R52 requires it to follow the new path hash. The test now asserts the renamed row is searchable at the new path with a new `doc_id`; the Windows and WSL runs pass.
- 2026-12-05 — llm:deepseek-v4.1-flash — PR review hardening landed and verified: segment checksums/sizes in the manifest, 16-segment compaction, a process-wide mmap snapshot cache, manifest-first unlink with startup/commit sweep, streamed compaction and batched rebuild, O(1) pending upserts, batched applier lookups with `busy_timeout` and `DiskFull` preservation, folded/NFD-safe custom BM25, bounded `incremental_vacuum`, history-table-only cleanup, quarantine component removal, streamed lexical rebuild, and the f16 midpoint fix. Added a 64-commit compaction/pinned-snapshot regression test and a 20k-row streamed-compaction test. `cargo test --workspace`, both clippy runs, deny, spec/plan checks, and the frontend suite are green.
- 2026-12-05 — llm:deepseek-v4.1-flash — WP-1.8 smoke gate found the structure chunking switch regressed lexical nDCG@10 by 2.33 points (filename_partial 0.2741 → 0.0409). ADR-0069 restored `poc-v1` as the deployed default and returned S5.3/S5.4 to Wave 5's benchmark gate; the structure chunker, heading-path plumbing, and profile override remain implemented. Re-running the same gate with the PoC window gives 0.36991 baseline vs 0.37683 candidate (no regression). S5.2 stays queued.
- 2026-12-05 — llm:deepseek-v4.1-flash — S6.1 landed: full hardware-free §5 suite green (`cargo fmt --all --check`, clippy with and without `hw-tests`, `cargo test --workspace`, `cargo deny check`, spec/plan checks and their unit tests, frontend format/theme/i18n/unit/build). Post-chunking regressions fixed: engine generation-seeding helpers use the `int8` vector encoding so they no longer create a replacement generation, the short-extraction lane fixture supplies a block, the strict-phrase test accounts for short documents now being indexed, and `merge_tiny` guards a single chunk left by a forward merge (regression test `a_forward_merge_to_one_tiny_chunk_does_not_panic`). Handed off with S5.2 evidence queued.
- 2026-12-05 — llm:deepseek-v4.1-flash — S2.6 and S3.1–S3.6 landed: `mmap.rs`, `flat-int8-mmap` (64-byte headers, 28-byte rows, per-vector int8 scale, versioned snapshots and `MANIFEST.json`), SIMD-style 32-lane scan kernel with bounded slabs, `f16le` rescoring, applier/outbox replay/rebuild, production default backend, compaction, conformance/crash/corruption tests, and the release microbenchmark. `cargo test -p seeky-store -p seeky-engine` and `spec_tests.py --check` green.
- 2026-12-05 — llm:deepseek-v4.1-flash — S1.2 and S2.1–S2.5 landed: SPEC-0006 v0.11, SPEC-0007 v0.18, SPEC-0001 §5.3; `codec.rs`; schema v11 with 8 KiB pages, incremental auto-vacuum, rowid `f16le` cache, zstd passages, contentless-delete FTS5, no `file_contents`; Rust preview reconstruction and custom BM25 term counting; pre-release quarantine; `IncrementalVacuum`/`RebuildLexical` writer commands; 1 GiB reader mapping. `cargo test -p seeky-store` green (66 lib + all integration targets).
