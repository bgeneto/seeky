# ADR-0038 — Release 1.0 ships CPU-only; NPU acceleration is deferred

- **Status:** Accepted (maintainer decision, 2026-11-29); decisions 1 and 3 amended by [ADR-0050](0050-opt-in-cuda-acceleration-pack-in-1-0.md) (superseded) and [ADR-0053](0053-webgpu-replaces-cuda.md) (opt-in WebGPU pack in 1.0; NPU stays deferred)
- **Date:** 2026-11-29
- **Related:** [vision](../product/vision.md) P1, P2, §7;
  [ADR-0016](0016-cpu-first-npu-ready-execution.md);
  [ADR-0019](0019-single-inference-engine.md);
  [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md);
  [SPEC-0012](../specs/SPEC-0012-execution-providers-and-npu.md);
  plan Phase 5; WP-0.6 gate report (K3)

## Context

The WP-0.6 gate fired kill-criterion K3: Intel NPU vector parity fails on
ONNX Runtime's OpenVINO EP (OpenVINO 2025.1, NPU driver 32.0.100.3717), so
`Auto` already selects CPU only. Phase 5's exit evidence requires at least one
NPU validated with parity, and WP-5.2 to WP-5.4 each need physical NPU
hardware and a person. Keeping NPU acceleration in the 1.0 scope ties the
release to vendor runtime and driver updates outside the project's control.

P1 (CPU-first) already guarantees every budget is met on CPU. P2 (NPU-ready)
asks that the engine *can* use NPUs through ONNX Runtime execution providers
with CPU parity and fallback; it does not require that 1.0 ship an NPU speedup.

## Decision

1. **Release 1.0 ships CPU-only inference.** No NPU execution provider is
   selected, shipped, or downloaded by 1.0; `Auto` resolves to CPU. The vision
   §7 in-scope line becomes "CPU inference everywhere", and "NPU acceleration"
   moves to the post-1.0 deferred list.
2. **P2 stays as an architectural rule.** The execution-provider abstraction,
   parity-on-load, CPU fallback, and manifest provider metadata (SPEC-0005,
   SPEC-0012, WP-5.1) remain; no code may assume CPU-only in a way that blocks
   adding a provider later (no hardcoded provider, no removal of the provider
   trait).
3. **Phase 5 is split.** WP-5.1 (provider layer, hardware detection, CPU
   fallback) and WP-5.7 (freeze the PoC CUDA path) stay in 1.0. WP-5.2 to
   WP-5.6 (Intel, Qualcomm, AMD, Apple NPUs, Windows ML) are deferred
   post-1.0 and leave the maintainer queue. Phase 5's 1.0 exit evidence is:
   the provider layer selects CPU with parity-checked fallback, `Auto` never
   selects a provider slower than CPU, and R6 is met on CPU.
4. **No K3 re-test is scheduled.** It is reopened only with the post-1.0 NPU
   work, under the same parity bar.
5. **Unchanged:** the opt-in GPU quality tier of ADR-0025 is not decided here;
   it stays optional, never the default, and governed by its own gates.

## Consequences

- The 1.0 critical path no longer waits for NPU hardware, vendor EPs, or
  drivers; WP-5.2 to WP-5.4 stop being maintainer hardware stops for 1.0.
- 1.0 makes no NPU speed or energy claim, and the UI shows no NPU option
  that does nothing (ADR-0012 minimal UI).
- Hardware-conditional NPU EP libraries do not ship in 1.0, so their size
  budget matters only for the GPU tier and the later NPU work.
- Forbidden for 1.0: claiming NPU acceleration in release notes or the UI;
  removing the provider abstraction because 1.0 does not use an NPU.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Re-test K3 on newer ORT/OpenVINO/driver before the Phase 5 exit | Blocks 1.0 on outside releases and on hardware sessions, for an optional speedup |
| Lower the parity bar to pass K3 | Mixing vectors with different numerics breaks the single-space rule (ADR-0019, ADR-0023) |
| Drop P2 entirely | A vision change beyond this decision; the provider layer costs little and keeps the path open |

## Evidence

- WP-0.6 gate report: `docs/benchmarks/results/2026-11-27-ort-gate/summary.md`
  (K3).
- [D-0081](../archive/plans/decision-log.md#d-0081--release-10-ships-cpu-only-2026-11-29).
