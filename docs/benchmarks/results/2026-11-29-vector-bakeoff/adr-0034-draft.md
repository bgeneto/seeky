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
No `test` split is read. Stage B ran on T1-emulated hardware only: no physical
T1 device was available, so every latency figure is provisional and no
requirement is Verified.

## Decision

<!--PENDING-DECISION-->

## Consequences

<!--PENDING-CONSEQUENCES-->
