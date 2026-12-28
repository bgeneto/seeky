# ADR-0060 — An OCR pass ends at a wall-clock budget

- **Status:** Accepted (delegated: llm:claude-opus-5-5@5a22418c, 2026-12-04, ADR-0029); the engine id and revision in the "OCR identity" of decision 4 superseded by [ADR-0129](0129-a-new-ocr-model-does-not-read-pages-again.md)
- **Date:** 2026-12-04
- **Supersedes in part:** [ADR-0058](0058-large-document-work-budgets.md)
  decision 2, the `max_ocr_pages_per_pass = 500` default **as the bound of an
  OCR pass**. ADR-0058's other budgets, its input caps, its counted-partial
  rule, and decision 7 (per-pass, resumable OCR that excludes pages with
  valid provenance) stay in force, except decision 7's "enqueues the next
  page range at bulk priority": a stopped pass keeps its job pending in
  place with its trigger and priority (decision 3 below, which is also what
  the code does).
- **Related:** [SPEC-0009](../specs/SPEC-0009-ocr-asset-pack.md) §4.5, R18,
  R22, R25, R30; [SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) R17;
  [ADR-0018](0018-lexical-first-availability.md) (coverage grows in the
  background); [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md) (CPU OCR
  default); plan
  [`2026-12-04-indexing-ocr-and-provider-speed`](../plans/2026-12-04-indexing-ocr-and-provider-speed/plan.md)
  (Wave 4, decisions D5, D8, D11, D12).

## Context

ADR-0058 made OCR per pass and resumable, bounded by
`max_ocr_pages_per_pass = 500` (provisional). A page cap is the wrong unit
for that bound:

- **It holds the semantic lane for minutes.** At ADR-0058's own figures,
  500 pages is about 4.5 min at 0.55 s/page and about 11 min at 1.34 s/page
  on CPU. Nothing of the pass is written until it ends. A field log on a
  two-root workstation (plan §Context, Group A) showed `1 in flight`, a
  semantic rate of `0/s`, and coverage frozen for minutes while one scanned
  PDF was OCR'd, and every other semantic job waited behind it (P4).
- **Its cost depends on the hardware.** The same 500 pages take a GPU a
  fraction of the CPU time. A page count that suits a laptop CPU wastes the
  GPU's commit granularity; one that suits the GPU starves the laptop.
- **A pause throws the pass away.** A pause between pages returns
  `Deferred` and discards every page OCR'd in the pass
  (`crates/seeky-engine/src/indexing/ocr.rs`, the `GovernorMode::Paused`
  check in the page loop), so a long pass loses minutes of work to a pause.

Lowering the page cap alone (for example to 16) would commit sooner but
makes the work quadratic today: a resumed pass re-rasterizes every
committed page at 300 DPI to compute its raster hash before reusing it, so a
500-page scan at 16 pages per pass renders about 8,000 pages instead of 500.
ADR-0058 decision 7 already requires a pass to *exclude* pages with valid
provenance; the code does not yet do that. The fix for that is conformance
to ADR-0058, not a new decision (plan D11), and it is a precondition of this
ADR.

## Decision

1. **An OCR pass ends at a wall-clock budget.** A new setting
   `ocr.max_pass_ms`, **10,000 ms provisional**, bounds a pass: before each
   page, the pass stops if the time spent since it started is at or above
   the budget. A pass always OCRs **at least one page**, so a slow page never
   makes a pass empty.
2. **The page cap stays, as a ceiling.** `ocr.max_pages_per_pass` (default
   500, ADR-0058) still bounds a pass; the pass ends at whichever of the
   time budget or the page cap comes first. It protects a very fast provider
   from building one huge transaction.
3. **A stopped pass is a counted partial.** A pass that ends on the time
   budget, the page cap, a user pause, or a provider-benchmark quiesce guard
   commits the pages it finished as `PartialOcred`, with the remaining
   candidate pages counted as deferred, and leaves its job pending in place
   (it keeps its trigger and priority). The pass's passages are embedded at
   once. Only cancellation (shutdown, a user reindex, or a stale job; SPEC-0009-R25) still
   discards an uncommitted pass.
4. **A resumed pass does no committed work again.** Within one OCR identity
   (engine id, revision, preprocessing version) and one file content hash, a
   resumed pass starts at the first candidate page without stored provenance
   and never rasterizes a committed page (ADR-0058 decision 7). Raster-hash
   reuse applies only to a full re-OCR after an identity or content change.
   Total OCR work over all passes stays linear in the page count.
5. **The setting is hidden and clamped.** `ocr.max_pass_ms` is not shown in
   Settings. A stored value is clamped to **1,000–120,000 ms**; an absent or
   malformed value takes the default; an old settings file loads unchanged.
6. **The values are confirmed by a benchmark.** The 10,000 ms default and the
   page ceiling are provisional until a `seeky-bench` before/after report on
   an image-only PDF set (plan step S4.5) shows that time to the first
   committed page drops and total OCR wall time per file does not regress
   beyond the confidence interval. If it does regress, the default is raised
   (or the page cap restored as the bound) by a follow-up ADR, not silently.

**Forbidden by this ADR:** a pass that commits nothing because its first
page exceeded the budget; discarding finished pages on a pause or a
benchmark guard; re-rasterizing a committed page within an unchanged OCR
identity and file content; exposing `ocr.max_pass_ms` in the UI before the
report says a single default does not fit; logging page text, file names,
or paths with the pass timing (SPEC-0017; counts and durations only).

## Consequences

- **Positive:** coverage of a large scan advances about every 10 s on any
  hardware; other semantic jobs get the lane between passes; a pause or a
  speed test loses no finished OCR pages; a fast GPU still does many pages
  per pass; the counted-partial and backfill machinery of ADR-0058 is
  reused unchanged.
- **Negative:** more passes per large file means more transactions and more
  scheduling overhead per page; a wall-clock bound makes the number of pages
  per pass vary between runs and machines, so tests use a fake clock; the
  resume cursor must trust stored provenance, so a provenance bug would skip
  pages (tested: `resumed_ocr_pass_never_rasterizes_committed_pages`,
  `changed_identity_or_content_falls_back_to_raster_hash_reuse`).
- **Spec amendments:** SPEC-0009 v0.7 (plan step S1.5): R32 (the pass
  budget, the at-least-one-page rule, the page cap as a ceiling), R33 (the
  resume cursor), R34 (a pause or the benchmark guard stops between pages
  as a counted partial; cancellation still discards; supersedes R25's pause
  clause), R31 (idempotent re-enqueue), notes on R14, R25, and R30, and §4.5
  (the new key and its clamp). §4.5 now names the page-cap key the code
  reads, `ocr.max_pages_per_pass` (the retired `ocr.max_pages_per_file` is a
  fallback), instead of `ocr.max_ocr_pages_per_pass`, so no stored setting
  is lost.
- **Benchmark required:** the S4.5 report (I1/I3 on the image-only set,
  time to first committed page, total OCR wall time per file, pages
  rasterized per file, CPU and, where available, WebGPU).
- **Follow-ups, not this decision:** batched recognizer inference and the
  `DEFAULT` thread ceiling (a separate plan, D13); a blank-page prefilter
  (ADR-0058 follow-up).

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep 500 pages per pass | Holds the semantic lane for 4.5–11 min with nothing committed; the observed `0/s` stall. |
| Lower the page cap only (e.g. 16) | Without the resume cursor, re-rasterizing committed pages makes total work quadratic (~8,000 renders for 500 pages); with it, a fixed count is still too long on a slow CPU and too short on a GPU. |
| Commit after every page | One transaction and one embedding window per page; most of the per-pass overhead with no benefit over a ~10 s budget. |
| Adaptive page cap from measured s/page | Same effect as a time budget with more state and a warm-up problem on the first pass. |
| Show the budget in Settings | No evidence yet that one default does not fit; a hidden, clamped key keeps the UI minimal (ADR-0012). |

## Evidence

- Field log and screenshot summarized in the plan's Context, Group A
  (`1 in flight`, `0/s`, coverage frozen while one scanned PDF was OCR'd;
  text embedding at 6.72 files/s once OCR drained). Counts only; no
  document data.
- ADR-0058 §Alternatives: 500 pages ≈ 4.5 min at 0.55 s/page, ≈ 11 min at
  1.34 s/page.
- Code at the time of writing: `OcrRunConfig` in
  `crates/seeky-engine/src/indexing/ocr.rs` reads `ocr.max_pages_per_pass`
  (falling back to the retired `ocr.max_pages_per_file`), default 500; the
  page loop returns `Deferred { interrupt: Paused }` on a pause, discarding
  the pass.
- The confirming benchmark report is plan step S4.5:
  [`2026-12-04-ocr-pass-budget`](../../docs/benchmarks/results/2026-12-04-ocr-pass-budget/report.md).
  On a 24-page synthetic image-only page set with the real PP-OCRv6 CPU pack,
  the first committed page landed at 10,351 ms with the 10,000 ms budget
  versus 41,483 ms without it (4.0x earlier), total OCR wall time was
  41,443 ms versus 41,483 ms (-0.1 %), and both arms rendered each page once.
  The 10,000 ms default is confirmed; the field image-only PDF set remains a
  maintainer check because it is private.
