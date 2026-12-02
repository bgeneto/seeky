# ADR-0056 — Indexing batch window default: 128 passages, 32,768 tokens

- **Status:** Accepted (maintainer-directed, 2026-12-01; the value is the sweep's)
- **Date:** 2026-12-01
- **Amends:** the provisional pipeline window of 32 passages / 8,192 tokens
  ([SPEC-0007](../specs/SPEC-0007-indexing-pipeline.md) §5.4). The micro-batch
  inside `embed_passages` ([SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md)
  R12) is unchanged.
- **Related:** [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md)
  (full speed multiplies the window), [ADR-0053](0053-webgpu-replaces-cuda.md) decision 10,
  decision log D-0182 and D-0184.

## Context

The default window of 32 passages and 8,192 estimated tokens was never
measured. With cross-file windows (SPEC-0007-R19 v0.6), the window can
actually fill, so its size now matters. The maintainer asked that a benchmark
choose it rather than an argument.

## Decision

1. The default pipeline window is **128 passages** and **32,768 estimated
   tokens** (`DEFAULT_INDEXING_BATCH_SIZE`, `DEFAULT_INDEXING_BATCH_TOKENS` in
   `seeky-core`, read by `GovernorHint::default()`). The embedder keeps
   splitting each window into micro-batches of 32 passages / 8,192 tokens
   (`seeky-infer`), which is the configuration the sweep measured: no
   production code calls `apply_governor_hint`, so the window never reached the
   embedder's caps. Raising the micro-batch to 128 measured slower (CPU
   73.7–75.7, WebGPU 137.1–141.7 passages/s in three runs each).
2. Full speed keeps ADR-0025's multipliers (×4 passages, ×2 tokens).
3. `SEEKY_INDEX_BATCH_SIZE` stays a measurement knob for `seeky-bench`; the
   token budget it derives is `max(8192, 256 × size)`.

## Evidence

[`2026-12-01-batch-sweep`](../benchmarks/results/2026-12-01-batch-sweep/report.md)
on `sdc-s`, T2: from 8 to 128, CPU goes from 82.9 to 96.7 passages/s and WebGPU
from 123.0 to 163.7. Above 128 both stay flat within single-run noise
(256: 99.5 / 165.3; 512: 100.3 / 162.8). 128 is the smallest size on the plateau.

## Consequences

- A larger window holds the semantic lane longer between yield points; S5 is
  re-measured in the U4 report at this default.
- Engine tests that needed several windows use proportionally longer fixtures.
- `apply_governor_hint` has no production caller, so the governor's
  `indexing_threads` hint does not reach the embedder either. That is a
  separate defect, recorded in D-0184, to fix after 1.0 with its own
  measurement.
- Revisit on T0/T1 hardware or with a different default embedder.
