# The exact f32 scan's access shape — WP-2.9 follow-up

| Field | Value |
|---|---|
| Work package / spec | WP-2.9 follow-up (bug fix on the as-built `exact-f32` backend); SPEC-0006 R21–R24 |
| Change | `crates/seeky-store`: the vector scan streams vectors in bounded chunks into one reusable contiguous buffer, and read connections memory-map a bounded window of the index file |
| Gate(s) | S2 (hybrid stage p95 ≤ 120 ms, component-level, indicative) and R3 (peak memory ≤ 1.5 GB at 1M vectors) |
| Commit | the `perf(store): stream the exact f32 vector scan` commit on `fix/store-vector-scan` |
| Hardware tier | **T2 only**: Intel Core Ultra 7 265KF, 20 cores, 63.7 GB, Windows 11 Pro 10.0.26200, rustc 1.99.1. No T1 device; every latency figure is *latency-provisional*. |
| Split | `dev` only, on the WP-2.9 frozen inputs ([`vectors.json`](vectors.json)); no `test` split was read. |

This note is the follow-up WP-2.9 asked for ("the access-shape fix behind it —
the 570× is the per-row materialisation, not the encoding — as its own
`seeky-store` work package", [`report.md`](report.md) §4.5).

## 1. What the measurement found

WP-2.9 attributed the 454–628 ms p95 scan to the per-row BLOB materialisation.
Decomposing the same query on the same store (6,569 passages × 384 dims, one
session, p50/p95 in ms) shows the allocation is a small part of it:

| Step | p50 | p95 |
|---|---:|---:|
| The old query: every row materialised as `(i64, Vec<u8>)` | 220 | 226 |
| Decoding those blobs into one `Vec<f32>` per row | 3.9 | 4.3 |
| The dot products over the decoded rows | 1.7 | 1.7 |
| Fetch + decode + dot in one streaming pass, **no** mmap | 290 | 371 |
| `vector_entries` keys only (no cache join) | 0.5 | 0.8 |
| Join + `length(c.vector)`, i.e. the row lookup without the blob copy | 185 | 197 |
| Sequential scan of the whole space's cache rows | 23 | 24 |
| The old query, **same connection with `PRAGMA mmap_size=256 MiB`** | 14 | 15 |

So the copy is ~4 ms of a 220 ms query, and a pure Rust-side streaming rewrite
of the same SQL buys nothing measurable (290–371 ms). (These are one session's
numbers; §3 holds the quotable, repeated protocol.) The cost is **one random
page read per stored vector**: `ORDER BY ve.unit_id` walks the units in
`unit_id` order, and `embedding_cache` is physically in `(space_key, embed_key)`
order, so each of the 6,569 rows is a hash-ordered PK probe in a 2 MB page
cache — ≈30 µs each through the VFS against ≈3.5 µs sequentially. Nothing about
the query plan is wrong: `EXPLAIN QUERY PLAN` shows the primary-key search on
both tables, and a covering index was already ruled out in WP-2.9 §3.2 item 9.

## 2. What changed

1. **The scan streams** (`crates/seeky-store/src/db.rs`). `scan_embeddings`
   walks one cursor and hands the caller one step at a time: the unit ids and
   their vectors laid out row-major in one contiguous buffer, capped at 256 KiB
   of vectors (and 4,096 rows) per step, decoded in place with one reusable
   buffer. Nothing per row is allocated, and nothing per corpus is retained.
   The SQL text, the join, the `unit_id` order, the file pushdown, the
   `VectorSpace`/dimension checks and the metric arithmetic are unchanged, and
   so is the total order (score descending, unit ascending) that decides ties.
2. **Read connections memory-map a bounded window** of the index file
   (`crates/seeky-store/src/reader.rs`, `PRAGMA mmap_size=256 MiB`). Mapped
   pages are file-backed and reclaimable, so the window bounds what a scan can
   hold while removing the syscall per page; an index larger than the window
   keeps using the VFS beyond it, SQLite keeps the VFS path when it cannot map,
   and the pragma is best effort.

No schema change, no new dependency, no default or feature change, no change to
the quantized or HNSW challenger backends.

## 3. Results

Same store, same machine, same queries and depth, before and after the commit.
Protocol: three runs per slice per side, `--repeat 1` (the WP-2.9 sample plan
for `exact-f32`), report the **median** p50/p95; the spread is in the note under
the table.

| Slice | Docs × dims | Queries | Before p50 / p95 ms | After p50 / p95 ms | Speed-up (p50 / p95) |
|---|---|---:|---:|---:|---:|
| `mldr-pt` (`bekko-a25m`) | 6,569 × 384 | 200 | 199.5 / **256.0** | 15.3 / **16.5** | 13.0× / 15.5× |
| `beir-scifact` (`granite-311m-r2`) | 5,183 × 768 | 809 | 155.6 / **207.1** | 14.5 / **16.1** | 10.7× / 12.9× |

Per-run p95, before → after. `mldr-pt`: 218.0, 256.0, 293.2 → 27.0, 15.5, 16.5.
`beir-scifact`: 207.1, 249.7, 166.9 → 28.6, 15.7, 16.1. Run-to-run p95 moves by
±40 % on both sides, so only the order of magnitude is meaningful; the first
run after a rebuild is the slowest on the new code too (cold page cache). An
earlier pair of runs on the same host under heavier load measured the old path
at 380 / 346 ms p95 — the absolute number tracks the host, the ratio does not.

Per-pass detail on the pt slice from a five-pass run (p50/p95 ms): 18.6/33.1,
15.8/33.2, 15.5/31.4, 14.9/22.9, 17.0/53.0; on the en slice from a three-pass
run: 15.6/25.9, 15.3/19.3, 15.0/19.0. No pass regresses to the old range.

## 4. Parity evidence

- **Ranking, on the real dev slice.** A driver over the store (`crates/seeky-store/examples/vector-scan-probe.rs`)
  hashes every hit's unit id **and score bits** for all queries at depth 100.
  The digest is identical before and after, on every run, on both slices:
  `b61c5550ef9dacfc18602ffb46e69a9c43cabd7b677d928b3961edc3a00df41e`
  (`mldr-pt`) and
  `3841861261b34e60679ce19caece55d878f2704bba94064b2679f7b19892b2c4`
  (`beir-scifact`). So the change moves neither a score nor its position, which
  is stronger than "the same nDCG".
- **Old versus new in one test.** `streamed_scan_matches_the_materialised_reference`
  keeps the pre-change search body as a reference, seeds 8,193 rows over three
  256 KiB scan steps (with exact score ties every 97th row), and compares unit
  ids and `score.to_bits()` for dot and cosine, with `UnitFilter::All`, a file
  filter, an empty file set, and truncation at 100 / all / 7 / 50 / 3.
- **Errors.** `malformed_stored_vector_is_rejected` proves a non-blob, a
  wrong-length, and a non-finite cache row are still `Corrupt`,
  `DimensionMismatch`, and `NonFiniteVector`, and that a restored row serves
  again. Existing conformance tests (`tests/backend_conformance.rs`,
  `tests/storage.rs`, `tests/migration.rs`) pass unchanged.

## 5. Memory

Peak per scan = one 256 KiB step + at most 4,096 unit ids (32 KiB) + the hits
the caller keeps to sort (≈24 B × stored vectors: 24 MB at 1M). The old path
held one `Vec<f32>` per stored vector at once — 1.5 GB at 1M × 384 dimensions
before the hits — which on its own exceeds R3. The mmap window is at most
256 MiB of the file's start, file-backed and reclaimable rather than anonymous
memory; a larger index keeps using the VFS beyond it. **R3 at 1M vectors is
now bounded by the hits and the mapped window, not by the scan**; it is not
measured at 1M here (no Stage B run, §6).

What this fixes is the access shape, not the regime: at 1M passages the same
query still has to read every vector, so 260 ms of dot products and ~590 ms of
decode would remain on this host. S2 at scale is a quantization/flat-store
question ([ADR-0034](../../adr/0034-dense-vector-index-and-quantization.md),
Proposed), not a scan-shape one.

## 6. Threats to validity

1. **T2 only, and no Stage B.** Every number is one workstation's; no row exists
   at 100,000 or 1,000,000 passages, and no requirement is Verified.
2. **`dev` only.** The SDC `test` split was not read.
3. **Two slices, one domain each**, as in the bake-off.
4. **Before and after are not interleaved.** They were measured minutes apart
   on the same store with the same driver, three runs each; an A/B/A interleave
   would tighten the ratio, which sits at 12.9–15.5× at p95.
5. **The mmap window is a reader-connection pragma**, not a per-backend one: it
   changes the cost of every read on every backend. Lexical and filename
   queries read far fewer pages, so no regression is expected, and the
   workspace suite (including the crash and reconcile tests) passes with it.

## 7. Reproduction

```powershell
$env:CARGO_TARGET_DIR="<shared target>"
cargo build -p seeky-store --release --example vector-scan-probe

# Build once (~10-20 s for 5-7k documents), then reuse the store.
cargo run -p seeky-store --release --example vector-scan-probe -- `
  --dir <vectors>\bekko-a25m\mldr-pt --data-dir <scratch>\bekko-pt --repeat 1
cargo run -p seeky-store --release --example vector-scan-probe -- `
  --dir <vectors>\bekko-a25m\mldr-pt --data-dir <scratch>\bekko-pt --repeat 5 --reuse
```

The vectors are the WP-2.9 frozen matrices (not committed; pinned in
[`vectors.json`](vectors.json)), so the driver reproduces the bake-off's exact
inputs. `--repeat 1` is the old sampling plan; `--reuse` measures the same
store after a rebuild of the crate.
