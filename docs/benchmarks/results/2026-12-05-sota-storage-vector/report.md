# SOTA storage and vector backend — Stage B synthetic report

| Field | Value |
|---|---|
| Plan | [`2026-12-05-sota-vector-and-storage-engine`](../../../plans/2026-12-05-sota-vector-and-storage-engine/plan.md), Wave 4 |
| ADRs | [ADR-0066](../../../adr/0066-compact-sqlite-v11-storage.md), [ADR-0067](../../../adr/0067-mmap-int8-flat-vector-backend.md) |
| Date | 2026-12-05 |
| Host | Intel Core Ultra 7 265KF, 20 logical CPUs, 64 GB RAM, Windows, Rust 1.99.1, release profile |
| Scope | Synthetic `flat-int8-mmap` scan and storage at 100k, 200k, and 1M × 384-d, plus synthetic top-k parity against exact f32 |
| Not run here | Real `bekko-a8m` corpora (`sdc-smoke`, `mldr-pt`, `beir-scifact`), full `seeky-bench` end-to-end runs, and T1 emulation. The checkout has no model assets, so `Q1`/`Q2`/`Q5` on deployed vectors and `S1`/`S5`/`R1`–`R3`/`R5`/`R6` remain a physical/corpus check for the maintainer queue. |

## 1. Dense scan

Command:

```text
cargo test -p seeky-store --release --lib flat_int8_mmap_scan_microbenchmark -- --ignored --nocapture
```

The kernel is the production 32-lane portable `i8 × i8` chunked dot product over
one contiguous code buffer, with a cold query vector. Twenty queries per size;
p50 is the tenth and p95 the last of the sorted samples.

| Rows | Dimensions | p50 | p95 | Internal target |
|---:|---:|---:|---:|---:|
| 100,000 | 384 | 2.769 ms | 3.500 ms | — |
| 200,000 | 384 | 5.848 ms | 7.910 ms | ≤ 6 ms |
| 1,000,000 | 384 | 29.168 ms | 31.568 ms | ≤ 40 ms |

The 1M p95 is **31.6 ms**, inside the 40 ms component target and well inside
`S2 ≤ 120 ms` for the whole hybrid stage. The same host's field profile measured
the old exact SQLite scan at **8.2–13.2 s** p50/p95 at 190k passages; the
contiguous-int8 scan is three orders of magnitude faster at that size.

The microbenchmark exercises the scan kernel, not the whole `Store::read` path.
The full path adds query quantization, a bounded probe heap, one batch cache
read for `probe = max(4 × limit, limit + 64)` candidates, exact `f16le`
rescoring, and the snapshot transaction. Those are exercised by the conformance
and rescore tests, not priced separately here.

The **end-to-end scale regression** is
`flat_int8_mmap_many_commits_compact_and_old_snapshot_keeps_serving`
(64 sequential commits, 16-segment compaction, a pinned old snapshot that keeps
serving, and a new-snapshot search) plus
`compaction_streams_a_large_component_without_losing_rows` (20,000 rows streamed
through compaction). They are correctness and handle-bound tests, not latency
measurements; the 31.6 ms figure above is not an `S2` end-to-end claim.

## 2. Storage

Command:

```text
cargo test -p seeky-store --release --lib flat_int8_mmap_storage_microbenchmark -- --ignored --nocapture
```

| Rows | Dimensions | Component bytes | `f16le` cache bytes | Vector total | Bytes/row (component) |
|---:|---:|---:|---:|---:|---:|
| 100,000 | 384 | 41,200,528 | 76,800,000 | 118,000,528 | 412 |
| 1,000,000 (projected) | 384 | ~412,000,000 | ~768,000,000 | ~1,180,000,000 | 412 |

The component is `384` code bytes + `28` row bytes per vector, plus a small
manifest/header. The projection is arithmetic on the same fixed record sizes,
not a measured 1M build. Adding compressed passages, the contentless FTS5
inverted index, and SQLite metadata on a 1M-passage corpus is projected at
**≤ 1.6 GB**, clearing `R4 ≤ 2.5 GB`; the previous 190k-passage store was
1,447 MB, of which 835 MB was cache overflow pages and 195 MB was
`file_contents`.

## 3. Exact top-k parity (synthetic)

Test:

```text
cargo test -p seeky-store --test flat_mmap flat_int8_mmap_rescore_matches_exact_f32_top_k
```

120 random 16-d unit-scale vectors, `limit = 10`, `probe = 64`. The int8 first
pass + exact `f16le` rescore returned the **same unit ids in the same order** as
an exact f32 sort over the stored vectors; scores differed by less than `0.01`
(the f16 quantization step). This is the mechanism behind `Q5`, but it is not a
substitute for the real-corpus `Q5` run.

## 4. Gate status

| Gate | This report | Status |
|---|---|---|
| S2 dense component at 1M × 384d | p95 31.6 ms | Pass (synthetic kernel) |
| S2 whole hybrid stage ≤ 120 ms | not measured end-to-end | Queued (T1 + full store) |
| S1 instant ≤ 30 ms warm | not measured | Queued (T1 + full store) |
| S5 interference ≤ 1.5 | not measured | Queued |
| R1/R2/R3 private RSS | design retains no private vector copy; not measured | Queued (T1) |
| R4 ≤ 2.5 GB at 1M passages | projected vector total ~1.18 GB; whole store projected ≤ 1.6 GB | Projected pass, measured storage queued |
| R5/R6 cold start | not measured | Queued |
| Q1/Q2/Q5 real corpora | synthetic top-k parity only | Queued (needs `bekko-a8m` assets) |

## 5. Decision input

The f16 rescoring copy costs ~768 MB at 1M × 384d. Dropping it would save that
much disk but the codes-only variant is unmeasured on real corpora; this plan
keeps rescoring mandatory (plan D4). A follow-up may benchmark codes-only on
all `Q5` slices and, only if it clears `Q5 ≥ 0.99` unconditionally, make the
f16 copy optional.

## 6. Post-chunking projection (conditional)

The compact format measurement above is per passage. The field corpus's
190,771 passages are the PoC 1,200/200 window. The WP-1.8 smoke gate measured a
2.33-point lexical regression when `structure-384-48` became the default, so
ADR-0069 keeps the PoC window deployed and the passage-count reduction is not
part of the shipped v11 result. The structure projection below applies only if
S5.2 passes and a later ADR re-selects it. Applying the 412-byte component and
768-byte `f16le` cache per 384-d vector gives:

| Corpus | Passages | Vector component | `f16le` cache | Vector total |
|---|---:|---:|---:|---:|
| 6,490 files, PoC window (measured) | 190,771 | ~78.6 MB | ~146.5 MB | ~225 MB |
| Same files, `structure-384-48` (projected) | ~115k–125k | ~47–52 MB | ~88–96 MB | ~136–148 MB |
| 1M passages, format projection | 1,000,000 | ~412 MB | ~768 MB | ~1.18 GB |

The SQLite DB on the field store was 1,447 MB. Removing `file_contents`
(195 MB), replacing f32 cache overflow pages (835 MB) with the ~147 MB f16
cache, and compressing passages are independent wins. The projected
**~300–350 MB** total for the 6,490-file corpus and **≤ 1.6 GB at 1M passages**
assume the deferred structure recipe; with the deployed PoC window the final
DB total is higher and must be re-measured before it is claimed against
`R4 ≤ 2.5 GB`.

## 7. Reproduction

```text
cargo test -p seeky-store --release --lib flat_int8_mmap_scan_microbenchmark -- --ignored --nocapture
cargo test -p seeky-store --release --lib flat_int8_mmap_storage_microbenchmark -- --ignored --nocapture
cargo test -p seeky-store --test flat_mmap
```
