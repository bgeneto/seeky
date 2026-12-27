# ADR-0053 — WebGPU replaces CUDA as the 1.0 GPU acceleration path

- **Status:** Accepted (maintainer direction, 2026-11-30); decision 7's measurement and tie rule
  refined by [ADR-0061](0061-speed-test-methodology-and-auto-tie-rule.md); decisions 1, 8, and 9
  amended by [ADR-0073](0073-first-run-webgpu-and-onboarding-calibration.md)
  (hardware-conditional first-run inclusion and onboarding calibration); decision 8 superseded in part by
  [ADR-0125](0125-the-default-is-economical-and-full-speed-is-fast.md) (the switch for background indexing is off by default)
- **Date:** 2026-11-30
- **Supersedes:** [ADR-0050](0050-opt-in-cuda-acceleration-pack-in-1-0.md)
- **Amends:** [ADR-0038](0038-release-1-0-cpu-only-npu-deferred.md) decision 1
  (1.0 is no longer CPU-only inference; NPU stays deferred) and decision 3
  (WP-5.7); [ADR-0016](0016-cpu-first-npu-ready-execution.md) decision 3 (GPUs
  stay opportunistic); [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md)
  items 3 and 8 (the WebGPU pack counts as the explicit GPU opt-in);
  [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md) decision 3 (no
  second vendor origin is needed); [ADR-0022](0022-permissive-license-gate.md)
  (the WebGPU plugin is MIT and a normal `allowed` asset; no
  `vendor_user_accepted` runtime ships in 1.0)
- **Related:** [vision](../product/vision.md) P1, P2, P3, P4, P7, P8, §4;
  [ADR-0019](0019-single-inference-engine.md) (ONNX Runtime only, parity,
  one vector space); [ADR-0023](0023-multimodal-ready-engine.md);
  [ADR-0037](0037-d2-default-download-350-mb.md) (D2);
  [ADR-0040](0040-locked-budgets-v1.md); [ADR-0043](0043-default-text-embedding-model.md);
  [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md);
  [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md),
  [SPEC-0012](../specs/SPEC-0012-execution-providers-and-npu.md),
  [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md),
  [SPEC-0014](../specs/SPEC-0014-desktop-experience.md); decision log D-0157

## Context

[ADR-0050](0050-opt-in-cuda-acceleration-pack-in-1-0.md) accepted an opt-in
NVIDIA CUDA acceleration pack for 1.0. The spec revisions that carry it are
accepted, but **no CUDA implementation exists**: the WP-5.8/WP-5.9/WP-6.7/7.11
branches are still at `origin/main`, and the only CUDA code left in the tree is
the frozen `cuda-poc` developer probe.

The maintainer now wants the GPU path to cover every vendor, not only NVIDIA,
and to avoid the CUDA stack's size and licence handling. ONNX Runtime's native
**WebGPU execution provider** does that without changing Seeky's inference
engine, model graphs, or index format. It is an EP plugin library that uses
Dawn: Direct3D 12 on Windows, Vulkan on Linux, and Metal on macOS. It is MIT
licensed, so Seeky can publish it as a normal asset, and its archive is roughly
two orders of magnitude smaller than the CUDA stack.

### Measured probe (2026-11-30, maintainer workstation)

Environment: Windows 11 x64, NVIDIA RTX 3090, ONNX Runtime 1.32.0, WebGPU plugin
0.6.0, deployed Bekko A8M `text_published_mixed.onnx` (the same graph the default
embedder ships), 16 committed parity vectors.

| Check | Result |
|---|---|
| Parity, CPU vs WebGPU (Vulkan) | min cosine 0.999770, mean 0.999867; threshold 0.99 |
| CPU vs WebGPU vectors | min cosine 0.999999999998 |
| Node placement (Vulkan) | 221 `WebGpuExecutionProvider` nodes, including all 25 MatMul; 95 CPU nodes |
| 64 tokens, batch 1, p95 | 3.31 ms CPU / 2.65 ms WebGPU |
| 512 tokens, batch 1, p95 | 21.83 ms CPU / 4.21 ms WebGPU |
| 256 tokens, batch 8 | 114 passages/s CPU / 962 passages/s WebGPU |
| Plugin archive | 18.1 MB Windows x64, 7.2 MB Linux x64 |
| CUDA stack (ADR-0050 estimate) | 1.5–2.5 GB installed |

A second Rust probe (`ort` 2.0.0-rc.15, API-31 bindings, ORT 1.32.0, the same
plugin and graph) reproduced the parity and confirmed that the plugin-EP API in
the pinned Rust binding is sufficient: `Environment::register_ep_library` plus
`SessionBuilder::with_devices`. ONNX Runtime's C API is backward compatible, so
the 1.31 bindings load the 1.32 runtime; a build check must keep proving the CPU
vectors are unchanged.

These are **model-level synthetic-token measurements**, not the WP-5.11 gate.
End-to-end indexing throughput on `sdc-s`, query latency during indexing (S5),
cold start (R6), peak RSS/VRAM, and Linux/macOS remain unmeasured. They decide
nothing until the gate report is committed.

### Why replace rather than add

Keeping CUDA as a second path would double the runtime, provisioning, parity,
and support surface for the same NVIDIA GPUs that WebGPU already reaches. The
CUDA pack also requires a second vendor origin, archive-plus-member hashes,
`vendor_user_accepted` terms, and a 1.5–2.5 GB download. WebGPU needs none of
that: one MIT plugin, one pinned Seeky asset, and the CPU execution provider in
the same runtime. There is no capability that CUDA provides to Seeky's deployed
graphs that justifies the extra path.

## Decision

1. **1.0 ships an opt-in WebGPU acceleration pack** for supported GPUs. It
   accelerates the **same** default models (text embedder, reranker when
   enabled, OCR) through ONNX Runtime's native WebGPU execution provider. It
   never changes a model, a variant, a `space_key`, an index generation, or the
   ranked output beyond the manifest parity tolerance. It is not the ADR-0025
   item 6 GPU *quality* tier; larger GPU-only models stay post-1.0.

2. **CUDA is removed, not frozen.** There is no `ProviderKind::Cuda`,
   `Backend::Cuda`, `cuda-poc` feature, CUDA freeze refusal, CUDA pack, CUDA
   offer, CUDA Settings row, or NVIDIA download origin in 1.0. Historical
   ADR-0050 and decision-log entries stay for traceability; no binding document
   describes CUDA as a shipped or planned 1.0 path. The speculative
   `vendor_user_accepted` licence class and its acceptance UI are not used in
   1.0.

3. **P1 is unchanged.** A GPU is never required and never the default. The
   default download (D2), every locked budget, and every gate stay defined and
   verified on T1 CPU-only. Without the pack, or with the pack and no usable
   GPU, Seeky behaves exactly as the CPU-only build. Uninstalling the pack
   returns the engine to CPU with no reindex.

4. **Platforms and backend.** 1.0 offers WebGPU on:
   - Windows x64 through Direct3D 12;
   - Linux x64 through Vulkan (the system Vulkan loader is a documented
     prerequisite);
   - macOS arm64 through Metal.

   Windows arm64 and Linux arm64 are supported by the plugin but are **not
   offered** until the same gate is run there; adding them is a documented
   platform-matrix update, not a new ADR. No other GPU API ships in 1.0.

5. **Runtime and binding.** The shipped ONNX Runtime is **1.32.x** (the CPU and
   WebGPU paths share one runtime), and the WebGPU plugin is **0.6.x**, both
   pinned by SHA-256 in the compiled-in asset manifest. The Rust binding is
   `ort` 2.0.0-rc.15 (API-31); ONNX Runtime's C API is backward compatible, and
   one `hw-tests` build check proves the CPU vectors of this runtime equal the
   previous reference before the upgrade ships. The plugin is registered from
   an absolute path inside the asset cache on the first WebGPU session; no
   `PATH`, `ORT_DYLIB_PATH`, `LD_LIBRARY_PATH`, or `DYLD_LIBRARY_PATH` is read
   or mutated.

6. **Parity decides per component, on the user's machine.** Every model
   component loaded on WebGPU runs the existing parity-on-load check
   (SPEC-0005-R17, SPEC-0012-R6) against its committed CPU reference vectors,
   keyed by the existing tuple (which includes the device fingerprint and ORT
   version). A component that fails parity never runs on WebGPU on that
   machine; the engine uses CPU for it and reports the refusal. No GPU-only
   variant, no relaxed tolerance, and no separate generation is introduced for
   provider acceleration. A component whose WebGPU parity cannot be met with
   the deployed graph is reported in the WP-5.11 report; fixing it is a new
   variant under the normal bake-off rules, never a silent change. ONNX Runtime
   may leave graph nodes on CPU when the WebGPU kernels do not cover them; the
   parity check, not node placement, decides whether the result may serve.

7. **Selection stays measured (ADR-0025 item 1).** `Auto` picks WebGPU for a
   workload only when the pack is installed, a supported GPU is present, parity
   has passed for that component, the power policy permits it, and its measured
   workload metric beats CPU by `providers.auto_min_improvement`. There is no
   fixed GPU-first order. `Explicit(WebGpu)` (and `Backend::WebGpu`) is offered
   in Settings when the pack is installed and a supported GPU is present; a
   failure falls back to CPU (SPEC-0012-R7, R8).

8. **Installing the pack is the explicit GPU opt-in of ADR-0025 item 3.**
   With the pack installed, background indexing may use the GPU **on AC
   power**; on battery it does not, unless the user started full-speed indexing
   (ADR-0025 item 4). Query-time selection ignores the power state, as before.
   Settings offer a switch "Use the GPU for background indexing" (default on
   once the pack is installed) so a user can keep the GPU for queries and full
   speed only.

9. **One pinned source, one normal asset.** The WebGPU plugin (and the DXC and
   Agility files the Windows build needs) is published by Seeky on the
   `assets-<manifest_id>` release (ADR-0042), content-addressed and licence
   gated as today. It is `allowed` under ADR-0022, so no vendor acceptance, no
   second origin, and no NVIDIA file is involved. The pack's download and
   installed sizes are reported, not budgeted: D2 does not apply to it
   (ADR-0037 already places hardware-conditional EP libraries outside D2).

10. **Gate for shipping the pack in 1.0** (WP-5.11 report, on the maintainer
    workstation, measured separately from every locked budget):
    - parity on WebGPU passes for the default embedder against its CPU
      reference (SPEC-0005 §4.1 thresholds), and is reported per component for
      the reranker and OCR;
    - indexing throughput on WebGPU (passages/s on `sdc-s`) is at least
      **2.0×** the T2 CPU figure measured in the same report, with the 95 % CI;
    - S5 interference ≤ 1.5 with WebGPU indexing active; cold start with the
      pack installed and a warm cache within R6 (≤ 3 s);
    - the pack's per-platform download and installed sizes, peak RSS, and peak
      VRAM are reported.
    If the gate fails, the pack still exists in the code but is not offered in
    1.0, through a superseding ADR, never silently.

11. **Unchanged:** NPU acceleration stays deferred post-1.0 (ADR-0038
    decisions 2–4); no other GPU vendor or API (DirectML, ROCm, TensorRT EP,
    oneAPI) ships in 1.0; ADR-0049's "no GPU OCR pack" still means no GPU-only
    OCR *model* — the default OCR model may run on WebGPU through this pack
    under decision 6.

## Consequences

- [vision](../product/vision.md) §4's in-scope line names the WebGPU pack
  instead of CUDA; P1–P8 are unchanged.
- SPEC-0012 is revised (v0.6): R31–R38 are superseded and R39–R46 carry the
  WebGPU provider, platform refusals, parity, measured selection, EP options,
  CUDA removal, and the gate. SPEC-0013 is revised (v0.8): the WebGPU pack is a
  normal MIT asset with per-platform members; the second origin,
  `vendor_user_accepted`, and NVIDIA acceptance record are removed.
  SPEC-0014 is revised (v0.6): the Settings row, offer copy, and `en`/`pt`
  strings name WebGPU; the CUDA freeze/refusal strings are retired.
- The plan adds WP-5.10 (WebGPU provider), WP-5.11 (WebGPU gate report,
  [human: hardware]), WP-6.8 (WebGPU pack provisioning), and WP-7.12 (Settings
  WebGPU). WP-5.8/5.9/6.7/7.11 are cancelled by this ADR; they were never
  implemented.
- Distribution grows by one hardware-conditional pack (archive 18.1 MB Windows
  x64 / 7.2 MB Linux x64; the installed Windows tree is larger because it
  includes DXC and the optional Agility files). The default download, D2, and
  every locked budget are unchanged.
- Support burden: a missing Vulkan loader on Linux, an unsupported GPU/driver,
  or a plugin load failure surfaces as a typed refusal with CPU fallback and a
  troubleshooting entry, never as a search error.
- GPU coverage widens to NVIDIA, AMD, Intel, and Apple GPUs on the supported
  platforms, while the shipped inference engine stays ONNX Runtime only
  (ADR-0019).
- **Forbidden:** making WebGPU the default or required; downloading any runtime
  other than the pinned Seeky WebGPU asset; publishing CUDA or NVIDIA files on
  a Seeky release; a GPU-only model or variant in 1.0; mixing vectors that fail
  parity; relaxing a locked budget for a GPU run; claiming a GPU speedup
  without the WP-5.11 report; describing CUDA as a 1.0 path.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep CUDA (ADR-0050) | Largest download, NVIDIA-only, proprietary runtime and vendor acceptance; it reaches fewer GPUs than WebGPU for more complexity |
| Ship CUDA and WebGPU together | Two GPU runtimes, two provisioning paths, two parity/support stories; CUDA adds no capability the deployed graphs need |
| WebGPU only on Windows (DirectML) | DirectML is Windows-only and in maintenance mode; the native WebGPU EP reaches Windows, Linux, and macOS through one provider |
| ROCm or TensorRT EP | Vendor-specific, larger, per-device engine builds; WebGPU already covers the same GPUs |
| CPU-only 1.0 | Maintainer decision: GPU acceleration is wanted in 1.0, and the engine is already shaped for a provider pack |
| GPU quality tier (larger models) in 1.0 | Needs its own bake-off and generation work (ADR-0025 item 6); provider-only acceleration delivers speed without changing results |

## Evidence

- Maintainer direction in session, 2026-11-30: replace the CUDA wave with
  WebGPU end to end and record the replacement in the ADRs, specs, and plan.
- Probe artifacts (local, not committed): `target/webgpu-probe/` in the
  `codex/bekko-webgpu` worktree — `CPU-results.json`, `Vulkan-results.json`,
  `D3D12-results.json`, `bench_bekko.py`, and the raw profiles. The committed
  summary and the gate report land under
  `docs/benchmarks/results/2026-11-30-webgpu-bekko/` and
  `docs/benchmarks/results/<date>-webgpu-gate/`.
- Rust plugin-EP path: standalone probe built against `ort` 2.0.0-rc.15 and
  ONNX Runtime 1.32.0, parity cosine 0.999999999999 on the deployed Bekko
  graph; the probe source is reproduced in the benchmark report.
- [ONNX Runtime WebGPU EP documentation](https://onnxruntime.ai/docs/execution-providers/WebGPU-ExecutionProvider.html);
  [plugin package files](https://pypi.org/project/onnxruntime-ep-webgpu/0.6.0/#files).
- Provider layer: WP-5.1 (SPEC-0012 R1–R14 Implemented, PR #72, PR #94).
- No speedup is claimed until the WP-5.11 report is committed.
