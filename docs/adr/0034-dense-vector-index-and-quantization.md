# ADR-0034 - Dense-vector index backend and quantization

- **Status:** Superseded by [0067](0067-mmap-int8-flat-vector-backend.md) (vector backend and quantization default; the exact-f32 control remains available behind the off-by-default `vector-challenger` feature for benchmark comparison)
- **Date:** 2026-11-29
- **Related:** [ADR-0020](0020-pluggable-index-backends.md),
  [ADR-0019](0019-single-inference-engine.md),
  [ADR-0022](0022-permissive-license-gate.md),
  [ADR-0023](0023-multimodal-ready-engine.md),
  [WP-2.9 report](../benchmarks/results/2026-11-29-vector-bakeoff/report.md)

## Context

[ADR-0020](0020-pluggable-index-backends.md) leaves every index backend
to a bake-off behind the SPEC-0006 §4.4 traits. The dense channel's as-built
implementation is an exact f32 scan: `ExactF32VectorIndex` asks SQLite for every
vector of the instance through the embedding-cache join and computes every dot
product in Rust. Recall is perfect and deterministic, and the scan's cost is
linear in stored bytes.

Two facts make that untenable past the smoke corpus. The disk budget (R4) is
2.5 GB per 1M passages for *all* components; 768-dimensional f32 vectors alone
are 3.07 GB, so the mid-size finalists cannot be stored exactly at all, and
384-dimensional f32 vectors leave almost nothing for lexical, filename, or page
overhead. And the search budget (S2) is 120 ms for the whole hybrid stage at
`sdc-m` scale (~1M passages), where a linear f32 scan has to read every vector
on every query; decision item 1 records the access-path measurement that came
out of it, taken at 5–6.5 thousand passages and fixed there, and Stage B is what
would price the same scan at 100k and 1M.

WP-2.9 built five challengers behind one off-by-default Cargo feature and one
external crate, measured them on the WP-2.6 finalists' own vectors over the same
fixed `dev` splits, and scored TREC runs with `seeky-bench`/`seeky-eval` only.
No `test` split is read. **Stage B did not run**: it is designed and scripted,
but no row at 100,000 passages completed inside the work package's timebox, so
no latency figure here is a T1 figure and no requirement is Verified.

## Decision

1. **The as-built dense channel's access path was the defect, and it is fixed.**
   In the WP-2.9 screen the exact f32 scan answered a query in 454–628 ms p95 at
   5.2–6.6 thousand passages — several times S2's 120 ms for the *whole* hybrid
   stage — and needs 6.3–6.6 GB per million passages against an R4 budget of
   2.5 GB for *all* components. The follow-up measured the cause: not the
   arithmetic, and not the per-row blob copy (≈4 ms of a 220 ms query), but one
   random page read per stored vector through the VFS, because the scan walks
   `unit_id` order over a cache table physically held in
   `(space_key, embed_key)` order. The scan now streams bounded steps (≤ 256 KiB
   of vectors) into one reusable buffer, and read connections memory-map a
   bounded 256 MiB window of the index file: the same store answers the same
   queries in **16.5 ms** p95 (`mldr-pt`, 384 dims) and **16.1 ms**
   (`beir-scifact`, 768 dims), **13.0–15.5×** and 10.7–12.9× faster, with
   bit-identical scores and order — a blake3 digest over every hit's unit id and
   score bits matches before and after on both slices (WP-2.9
   [`scan-fix.md`](../benchmarks/results/2026-11-29-vector-bakeoff/scan-fix.md)).
   The fix changes the access shape, not the regime: the scan is still linear,
   so at 1M passages it must still read every vector (≈260 ms of dot products
   plus ≈590 ms of decode on this host) and f32 still costs 6.3–6.6 GB per
   million. Those are the Stage B question and the compression question of item
   3, not a follow-up work package.
2. **The default nevertheless stays `exact-f32` in this ADR.** No challenger
   clears both Q5 and R4 at every dimension this round (item 3), no physical T1
   host was available, and Stage C on the SDC `test` split has not run. ADR-0029
   requires the reversible, conservative choice, and ADR-0031 sets the same
   precedent for a measured-but-unadopted replacement.
3. **The measured intersection of the gates is:**

   | Space | Clears Q5 | Clears R4 | Configuration |
   |---|---|---|---|
   | 384 dims | `int8-rescore` (1.0000), `usearch-f32` at ef ≥ 1024 (1.0000) | `int8` (0.47), `int8-rescore` (2.00), `binary` (0.13), `binary-rescore` (1.67), `usearch-i8` (0.53), `usearch-f32` (1.68) | **`int8-rescore`**: Q5 and R4 together, 0.56–0.66 ms |
   | 768 dims | `int8-rescore` (1.0000) | `int8` (0.85), `binary` (0.18), `usearch-i8` (0.92) | **nothing on both slices**: the rescoring copy alone is 3.92 GB; `int8` is 0.9909 pt / 0.9898 en at `gte-base` and 0.9707/0.9737 at `granite-311m`, and `usearch-i8` is 0.9431-0.9731 |

   Two configurations clear both gates at 384 dimensions, not one: `int8-rescore`
   (2.00 GB, 0.56–0.66 ms) and `usearch-f32` at ef ≥ 1024 (1.68 GB, 1.22 ms).
   `usearch-f32` is not rejected by a gate — it is rejected on build and update
   cost (item 4), and `int8-rescore` is preferred because it wins on latency
   (0.56–0.66 ms against 1.22 ms at ef 1024), because its ranking is exact on
   every model and slice with no recall dial to tune, and because it needs no
   new dependency or graph.
   `int8` without rescoring is the cheap 384-dimensional option only if a
   reviewer accepts its measured Q5 margin (report §2.2): on `mldr-pt` it passes
   on `bekko-a25m` (0.9908), `gte-base` (0.9909), and `arctic-v2` (0.9934), and
   fails on `bekko-a8m` (0.9896), `granite-97m-r2` (0.9455), and
   `granite-311m-r2` (0.9707); on `beir-scifact` it passes on `bekko-a8m`
   (0.9912), `bekko-a25m` (0.9913), and `arctic-v2` (0.9927), and fails on
   `gte-base` (0.9898), `granite-97m-r2` (0.9530), and `granite-311m-r2`
   (0.9737). Only `bekko-a25m` and `arctic-v2` clear 0.99 on both slices, so the
   margin is real but dimension- and model-dependent, never unconditional.
4. **Rejected with reasons.** A binary first pass cannot ship: without rescoring
   it loses up to 11.5 nDCG@10 points, and with rescoring its Recall@100 versus
   exact is 0.7782–0.9485, so a fifth of the exact top-100 never reaches the
   rescoring set. HNSW is not rejected as a technology, but at these corpus
   sizes it is a dial that must be bought: ef_search 64 gives 0.956 recall,
   256 gives 0.983–0.999 (still short of an unconditional 0.99), and 1024 is
   exact at 1.22 ms. `usearch-f32` at ef 1024 is therefore the second Q5 ∩ R4
   configuration (1.68 GB per million at 384 dims), and it loses on cost alone:
   75–150× the flat scan's build and 15–40× its per-change update, for a scan
   that already sits far inside S2. Matryoshka truncation is a
   quality decision, not a free saving: 256 of 384 dims costs 0.11–1.61 nDCG@10
   points, 128 costs 2.58–4.45.
5. **Dimension is a budget decision, not only a model decision.** R4 allows
   ≈448 dimensions for an f32 vector plus its int8 codes and leaves nothing for
   a 768-dimensional space. Any future default at 768 dimensions therefore needs
   one of: a superseding R4 budget, codes-only with an explicit Q5 waiver, or a
   Matryoshka space that is truncated *by policy* rather than per query.
6. **SQLite-vec is excluded, not priced.** The current release of the
   `sqlite-vec` crate does not compile on Windows (a `.c` file missing from the
   published package); the release that does compile registers the extension
   through `sqlite3_auto_extension`, an `unsafe` call that
   `crates/seeky-store` forbids and SPEC-0001 §5.3 does not audit. That is an
   integration cost, recorded rather than worked around in a crate that forbids
   `unsafe`. LanceDB was not entered: its condition ("only if lighter options
   miss the budget") did not fire, because the flat challengers close R4 with no
   new dependency.
7. **The challengers stay behind their off-by-default features and outside
   `IndexBackends`**, so no default path can select one before an accepted ADR
   names it. `usearch` 2.26.6 (Apache-2.0, ADR-0022 allowed) is an optional
   dependency of `vector-challenger-usearch` only; the default build, installer,
   and dependency graph are unchanged.

## Consequences

- **The default backend's selection, ranking, and goldens are unchanged.** Its
  access path was fixed (PR #66), with bit-identical scores: nothing is
  registered, and the new features are never enabled by the product.
- **The access-shape defect is fixed, so no follow-up work package gates
  quantization.** The 13.0–15.5× win came from the streaming scan plus the
  bounded mmap window in the as-built backend (decision item 1), and it is
  independent of whether the component is f32 or int8. What remains is scale,
  not access shape: at 1M passages the scan is still linear, so whether a flat
  component fits S2 there — and whether a graph repays its build and update
  cost — is Stage B's question (owner WP-2.9's Stage B round, which is also the
  next vector screen), not a `seeky-store` rewrite.
- **`VectorChange` carries no owning file**, so a component written purely
  through the writer cannot push a file filter down and declares no push-down
  instead of returning an empty list. Adoption needs the field — a SPEC-0006
  amendment owned by the component's adopting work package, exactly as WP-2.8
  needs `modified` in `FileChange`.
- **An adopted flat component is an external component** and takes SPEC-0006's
  instance contract: the generation marker and `GENERATION.json` with its file
  checksums, plus rebuild-when-invalid, from §4.1 and R19; the store-side
  accounting and reporting from §4.5 (`storage_report()`, R14); and idempotent
  outbox replay, and only that, from R17.
- **`bytes_per_dimension` is not the footprint.** USearch's measured index is
  1.68 GB per million at 384 dimensions (4 B/dim theoretical) because the graph
  is most of the file; the report prices measured bytes only.
- **The vector index area has no first-class budget checks.** Q5 and R4 were
  evaluated from committed runs and measured bytes because `seeky-bench bakeoff`
  has no `vector` area; adding one (Q5 and R4 as first-class rows) is a
  `tools/seeky-bench/src` follow-up owned by WP-2.9's Stage B round, which is the
  next vector screen.
- **The 768-dimension question is a budget decision**, owned where budgets
  change: R4 at 2.5 GB cannot hold a 768-dimensional space with rescoring (3.92
  GB) or even its f32 copy (3.15 GB), so a 768-dimensional default needs a
  superseding R4 budget under ADR-0029 (maintainer-gated, ADR-required), a
  codes-only space with a Q5 waiver, or a truncated Matryoshka space. Owner: the
  WP-2.6 embedding decision together with the methodology/R4 budget owner.
- WP-2.9 stays **In progress** until this ADR is accepted — or rejected with the
  report's decision section as the record. If a reviewer takes it forward, the
  next gates are Stage B on a physical T1, Stage C on the SDC `test` split under
  a predeclared confirmation, and a paired significance test path.

