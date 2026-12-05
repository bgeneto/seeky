# ADR-0067 — External memory-mapped `flat-int8-mmap` vector backend

- **Status:** Accepted (delegated: llm:deepseek-v4.1-flash@2026-12-05, ADR-0029; plan `2026-12-05-sota-vector-and-storage-engine`)
- **Date:** 2026-12-05
- **Related:** supersedes [ADR-0034](0034-dense-vector-index-and-quantization.md)
  and ADR-0048's `exact-f32` vector line; SPEC-0006 section 4.4,
  SPEC-0001 section 5.3, [ADR-0064](0064-memory-pressure-relief.md),
  [ADR-0020](0020-pluggable-index-backends.md), plan
  [`2026-12-05-sota-vector-and-storage-engine`](../plans/2026-12-05-sota-vector-and-storage-engine/plan.md)

## Context

The as-built dense backend is an exact f32 scan of vectors stored in SQLite.
At 190k passages it measured 8.2–13.2 s p50/p95, because the scan joins a
190k-row cache table in hash order and issues random page reads through the
VFS; at 1M passages the same access shape cannot meet `S2 <= 120 ms`.
Scanning one contiguous buffer of the same vectors takes 11.6–12.5 ms in f32
and 3–5 ms in int8 on the profiling host. Holding an f32 copy in private heap
would add 293 MB at 190k and 1.54 GB at 1M, conflicting with R1/R2/R3 and
ADR-0064.

## Decision

1. **`flat-int8-mmap` is the default vector backend.** It lives outside
   SQLite under `index/components/<build-key>/`; SQLite remains the source of
   truth and the embedding cache keeps `f16le` vectors for exact rescoring.
2. **On-disk layout is a sequence of immutable, checksummed snapshots.** Each
   commit writes a new `v<seq>.header` (fixed little-endian magic `SKFV`,
   format 1, dimension, metric, modality, applied sequence, row count, live
   count, space-key hash, tombstoned row indexes), `v<seq>.rows` (28 bytes per
   row: `unit_id i64`, `file_id i64`, `scale f32`, `norm f32`, `flags u32`) and
   `v<seq>.codes` (`row_count × dimension` contiguous `i8`). A new
   `MANIFEST.json` written to a temporary name, flushed, and renamed is the
   atomic publication; no mapped file is ever renamed or extended in place, so
   Windows sharing violations are impossible.
3. **Each vector carries its own symmetric scale** `max_abs / 127.0`, so
   incremental inserts and outlier rows cannot shift the quantization of rows
   already written. A row's codes are `round(v / scale).clamp(-127, 127)`.
4. **Reads are two-pass.** Pass 1 scans the mapped rows and codes
   sequentially, skipping tombstones, applying `UnitFilter::Files` through the
   stored `file_id` (`supports_pushdown = true`), and keeps the best
   `probe = max(4 × limit, limit + 64)` candidates. Above 100k live rows the
   scan is split into cache-aligned slabs over at most `min(4, cores / 2)`
   scoped threads with a deterministic merge. Pass 2 batch-fetches those
   candidates' `f16le` vectors from `embedding_cache` and ranks them exactly,
   so results match an exact f32 top-k for the probed set and no private heap
   vector copy is retained.
5. **Writes are append-only and crash-safe.** SQLite commits
   `vector_entries`, `embedding_cache`, and `index_outbox` first; the writer
   actor then applies outbox entries idempotently and publishes a new
   snapshot. On open, entries above `applied_through` replay. A missing or
   corrupt component is marked `invalid` and rebuilt from SQLite's
   `vector_entries` + `embedding_cache`.
6. **Compaction** rewrites the live rows when `tombstones × 5 > row_count` and
   `tombstones >= 1024`; otherwise deletes are tombstones. Old snapshot files
   are removed only when no reader holds them, with a startup sweep for
   unreferenced versions.
7. **Mapped bytes are read-only and audited** under SPEC-0001 section 5.3;
   truncated or mutated files yield typed `IndexError::Corrupt`/`Io`, never a
   panic or out-of-bounds read.
8. `exact-f32` remains available behind the off-by-default
   `vector-challenger` feature as the benchmark control until the plan's
   Stage B report is committed.

## Consequences

- Dense search becomes a sequential, cache-friendly scan with file-backed
  pages, so private heap use stays near zero and cold start does not load the
  corpus.
- Each commit publishes a full header plus only appended rows/codes; readers
  never block writers and never observe a torn snapshot.
- Disk holds one int8 code per dimension plus one `f16le` copy in the cache;
  the exact f32 copy is gone from the vector component.
- The backend depends on `memmap2` (seeky-store only) and an audited
  read-only mapping boundary; no `unsafe` is added outside it.
- Forbidden: comparing raw scores across instances or modalities, mapping a
  file for write from a reader, or publishing a snapshot by renaming over an
  existing mapped file.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| In-memory contiguous f32 cache | Adds 293 MB to 1.54 GB private RSS, breaks R1/R2/R3, and adds seconds of cold start. |
| The `vector_challenger` flat index | Loads codes and f32 into heap, duplicates full precision on disk, and uses one corpus-wide scale. |
| `usearch` HNSW | Much slower build/update, a C++ dependency, and needs a large `ef_search` to pass Q5 unconditionally. |
| ANN/IVF-PQ now | Unnecessary at ≤ 1M passages when an mmap'd int8 scan fits S2; the component contract leaves ANN as a drop-in replacement. |
| Rewriting a single `rows.bin` in place | A mapped file cannot be safely replaced or extended on Windows; versioned snapshots avoid the failure mode. |

## Evidence

- Field profile and microbenchmark in
  [`plan.md`](../plans/2026-12-05-sota-vector-and-storage-engine/plan.md)
  Context and goal.
- Benchmark report: `docs/benchmarks/results/2026-12-05-sota-storage-vector/`
  (Q5, S2, S5, R1–R4, R5/R6 at 100k, 200k, and 1M × 384d).
- Conformance and crash tests named by SPEC-0006 section 6.1.
