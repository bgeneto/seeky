# ADR-0066 — Compact SQLite storage v11: `f16le` cache, zstd passages, contentless FTS5, no `file_contents`

- **Status:** Accepted (delegated: llm:deepseek-v4.1-flash@2026-12-05, ADR-0029; plan `2026-12-05-sota-vector-and-storage-engine`)
- **Date:** 2026-12-05
- **Related:** [ADR-0034](0034-dense-vector-index-and-quantization.md),
  [ADR-0058](0058-large-document-work-budgets.md),
  [ADR-0065](0065-embedding-cache-orphan-grace.md), SPEC-0006,
  SPEC-0007, plan
  [`2026-12-05-sota-vector-and-storage-engine`](../plans/2026-12-05-sota-vector-and-storage-engine/plan.md)

## Context

Field profiling on a 6,490-file / 190,771-passage store measured 1,447 MB on
disk and 8.2–13.2 s dense queries. Three storage choices caused it:

1. `embedding_cache` was `WITHOUT ROWID` with a 1,536-byte `f32` BLOB. SQLite's
   index-B-tree inline payload limit spills every 384-d vector into a dedicated
   overflow page, so 273 MB of vectors occupied 835 MB.
2. `file_contents` stored a second uncompressed copy of every document next to
   uncompressed `passages.text` and the FTS5 index: 195 MB that no search path
   needs.
3. Legacy chunking and uncompressed text inflated passage rows and vectors.

The store has never shipped publicly. A clean pre-release schema break is
cheaper and safer than carrying v1–v10 migration code for databases that exist
only on development machines.

## Decision

1. **Schema v11 is created directly; pre-release stores are quarantined.**
   `PRAGMA user_version = 11`. A non-empty database with `1 <= user_version <
   11`, or the PoC fingerprint (`user_version` 0 with PoC tables), is moved
   with its `-wal`/`-shm` files into `quarantine/<timestamp>-seeky.db*` and a
   fresh v11 store is created. `user_version > 11` remains `SchemaTooNew`;
   an unrecognized non-empty file remains `UnrecognizedSchema`; neither is
   written to. The v11+ forward-migration harness (one `IMMEDIATE` transaction
   per step) stays.
2. **`embedding_cache` is a `rowid` table** with `UNIQUE(space_key, embed_key)`
   and a `f16le` vector BLOB (`dimension × 2` bytes). One symmetric
   IEEE-754 binary16 conversion lives in `crates/seeky-store/src/codec.rs`;
   non-finite inputs are rejected. The `encoding` column keeps recording the
   actual element encoding.
3. **Passage text is zstd-compressed** in `passages.text_zstd` (level 3).
   Decoding is bounded by a maximum output size and a corrupt or oversized
   BLOB is `StoreError::Corrupt`, never a panic or an allocation of the
   declared size.
4. **Lexical FTS5 is contentless with delete support:** `content=''`,
   `contentless_delete=1`. The writer inserts `(rowid, text)` and deletes by
   rowid; a rebuild streams decompressed `passages.text_zstd` from Rust.
   Custom BM25 `k1`/`b` (ADR-0046) counts analyzer-normalized term
   frequencies in Rust over the matched candidates instead of `highlight()`.
5. **`file_contents` is removed.** A document preview is reconstructed from the
   file's ordered passages of the active chunking, decompressing each passage
   and stitching its `[start_offset, end_offset)` span; non-contiguous spans
   (OCR pages, capped files) fall back to newline-separated joins. Incremental
   OCR uses the recorded character count on `file_coverage`, never a stored
   document text.
6. **Physical hygiene:** new databases use `PRAGMA page_size = 8192` and
   `PRAGMA auto_vacuum = INCREMENTAL`. A bounded
   `WriteCommand::IncrementalVacuum { pages }` runs during idle maintenance
   after orphan sweeps and generation garbage collection. Reader connections
   map up to 1 GiB of the database.
7. `file_coverage` records `extracted_chars` so a later incremental pass has
   the character cursor without reading document text.

## Consequences

- A fresh index is expected at roughly half the previous footprint: no
  overflow page per vector, no duplicate document text, compressed passages,
  and FTS5 storing only its inverted index.
- The as-built `exact-f32` scan stays available behind the diagnostic feature
  until the vector ADR's benchmark completes; the schema itself no longer
  stores `f32le` cache rows.
- A pre-release store opens empty after quarantine. This is allowed because no
  public release exists; a future schema change must add a real migration.
- FTS5 contentless tables cannot return stored text. Every code path that needs
  passage text decompresses `passages.text_zstd`; custom BM25 must keep its
  tokenization aligned with the recorded analyzer.
- Forbidden: writing document text twice, storing f32 cache vectors, storing
  uncompressed passage text, or reinstating `WITHOUT ROWID` for the vector
  cache.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep `WITHOUT ROWID` with `f32le` and only enlarge the mmap window | The overflow-page overhead and the 3–4 s scan at 1M passages remain; it cannot meet S2. |
| Keep `file_contents` compressed | Still duplicates text already in passages and keeps a second write target; reconstruction is cheap. |
| Keep `content='passages'` with uncompressed text | Leaves ~1.2 GB of text at 1M passages and prevents the footprint target. |
| Maintain v1–v10 migrations | No public databases exist; the migration surface would be dead weight and an untested risk. |
| Store `int8` only in the cache | Not measured against Q5; `f16le` keeps exact rescoring while the vector backend is benchmarked separately. |

## Evidence

- Field profile and plan measurements in
  [`plan.md`](../plans/2026-12-05-sota-vector-and-storage-engine/plan.md)
  Context and goal.
- Benchmarks: `docs/benchmarks/results/2026-12-05-sota-storage-vector/`.
- Tests named by SPEC-0006 v0.11 R41–R43 and SPEC-0007.
