# ADR-0034 — Dense-vector index backend and quantization (draft)

- **Status:** Draft proposal, held in this report directory (ADR-0029). It is
  **not** filed under `docs/adr/` yet — the WP-2.9 pull request is more than
  this draft (challengers, driver, measurements, report), so the proposal waits
  for the orchestrator to renumber-and-file it only if the maintainer or the
  acceptance reviewer takes it forward. ADR-0032 and ADR-0033 are taken.
- **Date:** 2026-11-29
- **Relates to:** ADR-0020 (pluggable index backends), ADR-0019 (single
  inference engine), ADR-0022 (license gate), ADR-0023 (one vector space per
  generation)
- **Evidence:** [WP-2.9 Stage A/B report](report.md)

## Context

[ADR-0020](../adr/0020-pluggable-index-backends.md) leaves every index backend
to a bake-off behind the SPEC-0006 §4.4 traits. The dense channel's as-built
implementation is an exact f32 scan: `ExactF32VectorIndex` asks SQLite for every
vector of the instance through the embedding-cache join and computes every dot
product in Rust. Recall is perfect and deterministic, and the cost is linear in
stored bytes with a per-row BLOB decode on top.

Two facts make that untenable past the smoke corpus. The disk budget (R4) is
2.5 GB per 1M passages for *all* components; 768-dimensional f32 vectors alone
are 3.07 GB, so the mid-size finalists cannot be stored exactly at all, and
384-dimensional f32 vectors leave almost nothing for lexical, filename, or page
overhead. And the search budget (S2) is 120 ms for the whole hybrid stage at
`sdc-m` scale (~1M passages).

WP-2.9 built five challengers behind one off-by-default Cargo feature and one
external crate, measured them on the WP-2.6 finalists' own vectors over the same
fixed `dev` splits, and scored TREC runs with `seeky-bench`/`seeky-eval` only.
No `test` split is read. **Stage B did not run**: it is designed and scripted,
but no row at 100,000 passages completed inside the work package's timebox, so
no latency figure here is a T1 figure and no requirement is Verified.

## Decision

1. **The as-built shape of the dense channel is measured unfit for product
   scale, and the defect is the access path, not f32.** At 5.2–6.6 thousand
   passages the exact f32 scan answers a query in 454–628 ms p95 — S2 is 120 ms
   for the *whole* hybrid stage — and needs 6.3–6.6 GB per million passages
   against an R4 budget of 2.5 GB for *all* components. Running the same dot
   products over one contiguous buffer returns the identical ranking in
   0.79–3.82 ms. The 570× is the per-row BLOB materialisation through the
   embedding-cache join (≈88 µs per passage per query), not the arithmetic, and
   not a missing index: the query already searches the cache by primary key.
2. **The default nevertheless stays `exact-f32` in this draft.** No challenger
   clears both Q5 and R4 at every dimension this round (item 3), no physical T1
   host was available, and Stage C on the SDC `test` split has not run. ADR-0029
   requires the reversible, conservative choice, and ADR-0031 sets the same
   precedent for a measured-but-unadopted replacement.
3. **The measured intersection of the gates is:**

   | Space | Clears Q5 | Clears R4 | Configuration |
   |---|---|---|---|
   | 384 dims | `int8-rescore` (1.0000), `usearch-f32` at ef ≥ 1024 | `int8` (0.47), `int8-rescore` (2.00), `binary*` (0.13–1.67), `usearch-i8` (0.53) | **`int8-rescore`**: Q5 and R4 together, 0.56–0.66 ms |
   | 768 dims | `int8-rescore` (1.0000) | `int8` (0.85), `binary` (0.18), `usearch-i8` (0.92) | **nothing**: the rescoring copy alone is 3.92 GB, and codes-only misses Q5 (0.9431–0.9731) |

   `int8` without rescoring is kept as the cheap 384-dimensional option only if
   a reviewer accepts Recall@100 0.9896–0.9934 against Q5's 0.99 — it passes on
   the two `bekko` spaces and fails on `granite-97m-r2` (0.9455 pt / 0.9530 en).
4. **Rejected with reasons.** A binary first pass cannot ship: without rescoring
   it loses up to 11.5 nDCG@10 points, and with rescoring its Recall@100 versus
   exact is 0.7782–0.9485, so a fifth of the exact top-100 never reaches the
   rescoring set. HNSW is not rejected as a technology, but at these corpus
   sizes it is a dial that must be bought: ef_search 64 gives 0.956 recall,
   256 gives 0.983–0.999 (still short of an unconditional 0.99), and 1024 is
   exact at 1.22 ms — for 75–150× the build and 15–40× the update cost of the
   flat scan, which was already 100× inside S2. Matryoshka truncation is a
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

- **No shipped behavior changes.** The default backend, the golden tests, and
  the WP-1.8 smoke gate are untouched: nothing is registered, and the new
  features are never enabled by the product.
- **A follow-up work package must change the access shape before any
  quantization ships.** This ADR selects a *component*, but the largest measured
  win — 150–400× — comes from not materialising every vector row per query. That
  is a `seeky-store` change to the as-built backend defined by SPEC-0006-R23 and
  belongs to its own work package with its own report; it is independent of
  whether the component is f32 or int8.
- **`VectorChange` carries no owning file**, so a component written purely
  through the writer cannot push a file filter down and declares no push-down
  instead of returning an empty list. Adoption needs the field (a SPEC-0006
  change), exactly as WP-2.8 needs `modified` in `FileChange`.
- **An adopted flat component is an external component** and carries
  SPEC-0006-R17: generation marker, manifest checksums, idempotent outbox
  replay, rebuild on corruption, and disk accounting.
- **`bytes_per_dimension` is not the footprint.** USearch's measured index is
  1.68 GB per million at 384 dimensions (4 B/dim theoretical) because the graph
  is most of the file; the report prices measured bytes only.
- **The vector index area has no first-class budget checks.** Q5 and R4 were
  evaluated from committed runs and measured bytes because `seeky-bench bakeoff`
  has no `vector` area; adding one is a follow-up in `tools/seeky-bench/src`.
- WP-2.9 stays **In progress** until this draft is filed, reviewed, and accepted
  — or rejected with the report's decision section as the record. If a reviewer
  takes it forward, the next gates are Stage B on a physical T1, Stage C on the
  SDC `test` split under a predeclared confirmation, and a paired significance
  test path.

