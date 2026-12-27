# ADR-0040 — Locked budgets v1

- **Status:** Accepted (D1 superseded by [ADR-0062](0062-installer-budget-200-mb.md); R3 superseded by [ADR-0064](0064-memory-pressure-relief.md); the mode in which I3 is measured set by [ADR-0126](0126-the-first-index-is-timed-at-full-speed.md); delegated: llm:deepseek-flash@2026-11-30, ADR-0029)
- **Date:** 2026-11-30
- **Related:** [methodology](../benchmarks/methodology.md) §5;
  [B0 performance report](../benchmarks/results/2026-11-30-baseline-b0/report.md);
  [B0 quality report](../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md);
  decision log D-0092, D-0093, D-0094, D-0095, D-0096;
  [ADR-0027](0027-progressive-reranking-budget.md) (S6),
  [ADR-0036](0036-q4-gate-counts-collapsible-duplicates.md),
  [ADR-0037](0037-d2-default-download-350-mb.md),
  [ADR-0038](0038-release-1-0-cpu-only-npu-deferred.md);
  WP-1.7

## Context

The methodology's S/I/R/D budgets have been provisional since Phase 0: they are
the product's latency, indexing, memory, and distribution targets, but they were
never fixed by an ADR. WP-1.7 exists to measure the B0 baseline and then lock
them. The B0 performance half is committed at `2cd9f68`; the quality half
(`1b8aaf4`, the same evaluated source tree) landed with PR #96. Together they
are the evidence this ADR locks against:

- **Performance** (T1-emulated, verified quiet window, 50 dev queries x 30
  repetitions, all suites): the as-built extractor indexes 5,589 of 9,000
  `sdc-s` documents (5,829 chunks), so this is a supported-subset baseline, not
  `sdc-m`. Measured: full-pipeline p95 15.25 ms (lexical) and 42.40 ms (dense);
  S5 1.302 and 1.477; query embedding p95 1.17 ms; indexing 645 and 53.0
  passages/s; I1 29.3/176.1 ms; I2 206.0 ms; idle RSS 19.7/750.4 MB; peak RSS
  61.8/920.8 MB; index-only disk 4.29 and 7.77 GB/1M; cold start 49.6 ms
  (lexical) and 26.58 s (dense, dominated by a 1,100-record parity-on-load
  fixture).
- **Quality** (`sdc-v1` dev, 322 non-code queries): PoC hybrid 0.2432 weighted
  nDCG@10 vs BM25-only 0.2264, a +1.67-point difference with a 95 % CI of
  [-2.11, +5.31] — a tie; 81.9-89.4 % of top-20 results are unjudged; the
  date-filtered category is structurally unanswerable because the generated
  corpus carries generation mtimes, not its declared `modified_at`.

The baseline therefore fixes what needs improving, but it does **not** verify
the budgets at `sdc-m` scale or the staged Instant/Hybrid/Refined emissions
(WP-4.3 merged after the measurement). The question is whether to keep the
targets provisional until a scale run exists, or to lock them now and treat the
gaps as recorded debt. The budgets are product decisions (ADR-0011, ADR-0016,
ADR-0019); leaving them provisional makes every Phase 1/2 claim unfalsifiable,
while locking them keeps the target stable and makes a miss visible.

## Decision

1. **Lock the Phase 1/2 budgets as v1 at their current values:**
   S1 30 ms, S2 120 ms, S3 400 ms (p95), S4 5 ms, S5 1.5, S6 1.5 s (p95);
   I1 2 s, I2 10 s, I3 30 min for ~100k passages (stretch 10 min), I4 5 s,
   I5 0 re-embedded passages;
   R1 300 MB, R2 600 MB, R3 1.5 GB, R4 2.5 GB per 1M passages, R5 1.5 s,
   R6 3 s;
   D1 25 MB, D2 350 MB (ADR-0037).
2. The conditions are unchanged: T1, CPU-only, warm, `sdc-m` scale (~1M
   passages) unless the row says otherwise; T1-emulated runs are labeled and
   are not a substitute for the physical-tier gate.
3. **O1-O4 and V1-V5 stay provisional** until their own Stage B (methodology
   §5.4/§5.6); this ADR locks no OCR or visual budget.
4. A budget is **verified** only by a scale run at the stated tier and corpus.
   The B0 reference is not that verification; it is the baseline the work starts
   from. Until the full-coverage `sdc-m` run exists, a budget is "locked, not
   yet verified" — never "met".
5. A miss is reported as a miss, never hidden or silently relaxed, and a locked
   value changes only through a superseding ADR. The B0 misses are on the
   record: R1 (750 MB headless), R4 (4.29 GB/1M lexical and 7.77 GB/1M dense,
   index-only), R6 (26.58 s), and I3 projected at about 31.4 min per 100k.
   S5 dense is at the ceiling rather than a miss: 1.477 against the 1.5 budget,
   CI [1.440, 1.502], so the interval does not exclude one.
6. No ranking-quality gate (Q1-Q8) is locked or claimed by this ADR. The B0
   quality half is dev-split evidence with a sparse pool and 62 % extraction
   coverage; Q1/Q2/Q3 remain open until the variant set and a deeper pool
   exist (WP-4.3/WP-3.4).
7. No NPU budget is locked. ADR-0038 keeps 1.0 CPU-only, so S6 and R6 are CPU
   gates and must not be read as NPU targets; NPU acceleration is a post-1.0
   concern.

## Consequences

- Phase 1/2 work now has fixed, falsifiable targets. The known misses are
  tracked as engineering debt with named follow-ups (parity fixture, ORT arena,
  int8-rescore, thread count), not as reasons to move the goalposts.
- The next full-coverage `sdc-m` run (after WP-3.4 wiring) is the verification
  gate; it may confirm, or produce a miss that needs a superseding ADR.
- The methodology's status and §5 wording move from "provisional" to "locked v1
  (O/V provisional)"; the values and definitions do not change.
- The quality evidence is in the tree (PR #96) before this status line was set;
  an Accepted ADR never links a report that is not in the tree
  (methodology §11).
- B0's schema-1 config hashes are not compared with schema-2 runs (ADR-0039);
  the budget values are schema-independent.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the budgets provisional until `sdc-m` verifies them | Leaves every Phase 1/2 claim unfalsifiable and repeats the current ambiguity; a target does not need to be met to be locked |
| Adjust the values to the B0 subset numbers | Codifies an unoptimized, 62 %-coverage baseline as the product target and abandons ADR-0011's slimming and ADR-0016's speed intent |
| Lock only the budgets the B0 verifies | Creates a two-tier budget regime; the unverified ones (S1-S3 staged, S4, S6, R2, R6) are exactly the ones that need a stable target |
| Lock O/V too | Their Stage B does not exist yet; locking unmeasured OCR/visual numbers would be a fabricated gate |

## Evidence

- [B0 performance report](../benchmarks/results/2026-11-30-baseline-b0/report.md)
  (`results.json` for both configs; quiet window verified; commit `2cd9f68`).
- [B0 quality report](../benchmarks/results/2026-11-30-baseline-b0/quality-dev.md)
  (PoC vs BM25-only, 322 dev queries, paired CI, unjudged rates).
- Decision log D-0092 (perf half), D-0093 (schema-2 re-baseline), D-0094
  (quality half and its blocked variants).
- [ADR-0037](0037-d2-default-download-350-mb.md) (D2 350 MB) and the WP-9.1
  distribution summary
  [`2026-11-29-distribution/summary.md`](../benchmarks/results/2026-11-29-distribution/summary.md)
  for D1 (a provisional pass without PDFium; the final per-platform size is
  WP-9.4).
