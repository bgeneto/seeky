# ADR-0057 — The WebGPU pack ships in 1.0 at the measured 1.65× indexing ratio

- **Status:** Accepted (maintainer decision, 2026-12-01); decision 1's "opt-in exactly as ADR-0053 decisions 3, 7, and 8 describe" amended by [ADR-0073](0073-first-run-webgpu-and-onboarding-calibration.md) (the first-run plan carries the pack on a capable host)
- **Date:** 2026-12-01
- **Supersedes:** [ADR-0053](0053-webgpu-replaces-cuda.md) decision 10, the
  indexing-throughput criterion only (≥ 2.0× T2 CPU). Every other part of
  ADR-0053, including the rest of decision 10, is unchanged.
- **Related:** [SPEC-0012](../specs/SPEC-0012-execution-providers-and-npu.md)
  R46 (v0.7), [ADR-0056](0056-indexing-batch-window-default.md), decision log
  D-0185, the [U4 gate report](../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md).

## Context

ADR-0053 decision 10 made the WebGPU pack's 1.0 offer conditional on a
WP-5.11 report showing, among other criteria, `sdc-s` indexing throughput on
WebGPU of at least 2.0× the T2 CPU figure. If the gate failed, the pack would
not be offered in 1.0, "through a superseding ADR, never silently".

The WP-5.11 report (Windows 11 x64, RTX 3090, D3D12, five interleaved fresh
runs per backend) measured:

| Criterion | Threshold | Measured | Result |
|---|---|---|---|
| Default-embedder parity | manifest tolerance 0.99 | 0.999867 mean, 0.999770 min | Pass |
| Indexing ratio | ≥ 2.0× | **1.6455×**, 95 % CI [1.5397, 1.7071] | Miss |
| S5 interference | ≤ 1.5 | 1.21 (CPU 1.42) | Pass |
| R6 cold start | ≤ 3 s | 2.63 s | Pass |
| Peak RSS / VRAM | reported | 0.92 GB / ≈ 2.0 GiB over baseline | Reported |
| Pack sizes | reported | Windows 43.9 MB, Linux 17.7 MB, macOS 15.4 MB installed | Reported |

The miss is structural, not a defect in the GPU path: 17.7 s of the 86 s CPU
run is extraction, lexical indexing, and writes that no accelerator touches,
and the semantic lane embeds one 32-passage micro-batch at a time with
synchronous commits in between. The GPU halves the embedding share of the run
and lowers search interference while indexing. The maintainer decided that
this is worth offering in 1.0.

## Decision

1. **The WebGPU pack is offered in 1.0** on the platforms ADR-0053 decision 4
   names, opt-in exactly as ADR-0053 decisions 3, 7, and 8 describe.
2. **The indexing-throughput criterion becomes a floor of 1.5×** the T2 CPU
   figure measured in the same report, with the 95 % CI reported
   (`MIN_INDEXING_RATIO = 1.5` in `seeky-infer`'s gate module). 1.5× is below
   the lower CI bound measured here (1.54), so the measured pack passes, and a
   future regression to near-CPU speed still fails the gate. Parity, S5 ≤ 1.5,
   R6 ≤ 3 s, and the reporting rows are unchanged.
3. **No speedup above the measured figure is claimed.** User-facing text and
   release notes describe the pack as "about 1.6× faster indexing on the
   measured GPU", never as 2× or more, until a later report measures it.
4. **Linux x64 and macOS arm64** keep SPEC-0012 Q13: until their own gate
   rows run on their hardware lanes, they report the pack as unvalidated
   rather than claiming parity or speed.
5. **Raising the ratio is post-1.0 work** with its own report: per-provider
   micro-batch caps (the missing `apply_governor_hint` call, D-0184) and
   overlapping commits with the next embed.

## Consequences

- SPEC-0012 v0.7 changes R46's threshold to ≥ 1.5× and cites this ADR; R46 is
  Implemented with the U4 report and `webgpu_gate_verdict_checks_all_decision10_criteria`.
- WP-5.11's Windows gate is done, with R42's `hw-tests` parity row passing;
  R39's `hw-tests` row and the Linux/macOS lanes remain.
- ADR-0053 stays Accepted, with decision 10's throughput criterion superseded
  by this ADR.
- **Forbidden:** lowering the floor again or dropping the CI without another
  ADR; claiming a speedup the report does not show.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Follow ADR-0053 decision 10 and not offer the pack in 1.0 | Maintainer decision: a measured 1.65× with lower interference is worth shipping as an opt-in pack |
| Drop the throughput criterion | Leaves no guard against a regression that makes the pack slower than CPU |
| Keep 2.0× and delay 1.0 for batching work | The maintainer wants 1.0 released now; the batching work needs its own measurement |

## Evidence

- [U4 gate report](../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md),
  `indexing-runs.json`, `throughput-summary.json`, `perf-cpu/`, `perf-webgpu/`.
- [WebGPU parity summary](../benchmarks/results/2026-11-30-webgpu-bekko/summary.md).
- Maintainer instruction in session, 2026-12-01: "write an ADR that ships it
  at 1.65×".
