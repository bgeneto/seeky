# ADR-0050 — Release 1.0 offers an opt-in NVIDIA CUDA acceleration pack

- **Status:** Superseded by [ADR-0053](0053-webgpu-replaces-cuda.md) (2026-11-30)
- **Date:** 2026-11-30
- **Amends:** [ADR-0038](0038-release-1-0-cpu-only-npu-deferred.md) decision 1
  (1.0 is no longer CPU-only inference; NPU stays deferred) and decision 3 (WP-5.7);
  [ADR-0016](0016-cpu-first-npu-ready-execution.md) decision 3 (the PoC CUDA
  freeze ends; GPUs stay opportunistic);
  [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md) item 3
  and item 8 (the CUDA pack counts as an explicit GPU opt-in);
  [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md) decision 3
  (one more pinned origin, for NVIDIA files only);
  [ADR-0022](0022-permissive-license-gate.md) (a vendor-fetched,
  user-accepted runtime class that Seeky never redistributes)
- **Related:** [vision](../product/vision.md) P1, P2, P3, P4, P7, P8, §4;
  [ADR-0019](0019-single-inference-engine.md) (ONNX Runtime only, parity,
  one vector space); [ADR-0023](0023-multimodal-ready-engine.md);
  [ADR-0037](0037-d2-default-download-350-mb.md) (D2);
  [ADR-0040](0040-locked-budgets-v1.md); [ADR-0043](0043-default-text-embedding-model.md);
  [ADR-0049](0049-cpu-ocr-default-ppocrv6-tiny.md);
  [SPEC-0005](../specs/SPEC-0005-model-manifest-and-ort-adapter.md),
  [SPEC-0012](../specs/SPEC-0012-execution-providers-and-npu.md),
  [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md),
  [SPEC-0014](../specs/SPEC-0014-desktop-experience.md); decision log D-0143

## Context

ADR-0038 made 1.0 CPU-only, and WP-5.7 froze the PoC CUDA path behind the
non-default `cuda-poc` feature (SPEC-0012-R23/R24). The maintainer wants
NVIDIA GPU acceleration available in the first release, accepting that the
CUDA download is large and happens only after the user opts in.

The engine is already shaped for it:

- ONNX Runtime is the only inference engine (ADR-0019) and is loaded
  dynamically (`ort` with `load-dynamic`), so the same deployed ONNX graphs
  can run on the CUDA execution provider with no model change. The default
  embedder's deployed graph is the vendor's mixed-precision export
  (ADR-0043), not a CPU-only int8 graph, so no GPU-specific variant is needed.
- WP-5.1 built the provider layer: hardware probe, measured per-workload
  `Auto`, parity-on-load against the CPU reference, all-or-nothing CPU
  fallback, power policy, and asset-cache-only library loading.

"Same models on the GPU" is true for the model files, but three things are
not free:

1. **Numerics.** CUDA kernels differ from CPU kernels. CUDA vectors may share
   an index generation with CPU vectors only within the manifest parity
   tolerance (SPEC-0005 §4.1); otherwise the single-space rule (ADR-0019
   decision 7) forbids it.
2. **Runtime.** The CUDA EP needs a CUDA-enabled ONNX Runtime build plus
   NVIDIA's CUDA runtime, cuBLAS/cuBLASLt, cuFFT, and cuDNN libraries —
   roughly 1.5–2.5 GB, under NVIDIA's proprietary licence terms, which
   ADR-0022 does not allow in Seeky's own asset release.
3. **Hardware.** Only NVIDIA GPUs on Windows x64 and Linux x64; macOS has no
   CUDA. A GPU is not always faster: batch-1 query latency is often better on
   CPU for compact models, and a laptop GPU costs battery.

## Decision

1. **1.0 ships an opt-in CUDA acceleration pack** for NVIDIA GPUs on Windows
   x64 and Linux x64. It accelerates the **same** default models (text
   embedder, reranker when enabled, OCR) through the ONNX Runtime CUDA
   execution provider. It never changes a model, a variant, a `space_key`, an
   index generation, or the ranked output beyond the manifest parity
   tolerance. It is not the ADR-0025 item 6 GPU *quality* tier; larger
   GPU-only models stay post-1.0.

2. **P1 is unchanged.** A GPU is never required and never the default. The
   default download (D2), every locked budget, and every gate stay defined and
   verified on T1 CPU-only. Without the pack, or with the pack and no usable
   GPU, Seeky behaves exactly as the CPU-only build. Uninstalling the pack
   returns the engine to CPU with no reindex.

3. **Parity decides per component, on the user's machine.** Every model
   component loaded on CUDA runs the existing parity-on-load check
   (SPEC-0005-R17, SPEC-0012-R6) against its committed CPU reference vectors,
   keyed by the existing tuple (which includes the device fingerprint and ORT
   version). A component that fails parity never runs on CUDA on that
   machine; the engine uses CPU for it and reports the refusal. No GPU-only
   variant, no relaxed tolerance, and no separate generation is introduced for
   provider acceleration. A component whose CUDA parity cannot be met with the
   deployed graph is reported in the WP-5.9 report; fixing it is a new variant
   under the normal bake-off rules, never a silent change.

4. **Selection stays measured (ADR-0025 item 1).** `Auto` picks CUDA for a
   workload only when it is installed, present, parity-validated, permitted by
   the power policy, and measured faster than CPU by
   `providers.auto_min_improvement`. There is no fixed GPU-first order.
   `Explicit(Cuda)` is offered in Settings when the pack is installed and an
   NVIDIA GPU is present; a failure falls back to CPU (SPEC-0012-R7, R8).

5. **Installing the pack is the explicit GPU opt-in of ADR-0025 item 3.**
   With the pack installed, background indexing may use the NVIDIA GPU **on AC
   power**; on battery it does not, unless the user started full-speed
   indexing (ADR-0025 item 4). Query-time selection ignores the power state,
   as before. Settings offer a switch "Use the GPU for background indexing"
   (default on once the pack is installed) so a user can keep the GPU for
   queries and full speed only.

6. **Two sources, one pinned manifest.**
   - The **CUDA-enabled ONNX Runtime build** (MIT; the same ORT version as the
     CPU runtime) is a normal Seeky asset on the `assets-<manifest_id>`
     release (ADR-0042), content-addressed and licence-gated as today. When
     the pack is installed, the engine loads this build for the whole process;
     it contains the CPU execution provider, so CPU and CUDA run in the same
     runtime and a policy change needs no restart (SPEC-0012-R12). A build
     check proves the CPU provider of the GPU build gives the same vectors as
     the CPU build at the same ORT version.
   - The **NVIDIA libraries** are never published by Seeky. The compiled-in
     manifest names NVIDIA's own redistributable archives at a second
     compile-time origin, `https://developer.download.nvidia.com/compute/`,
     each pinned by the SHA-256 of the archive and of every member the engine
     extracts. The client downloads them directly from NVIDIA, verifies both
     hashes, installs only the named members into the asset cache, and loads
     them from there only (SPEC-0012-R2 unchanged). Redirects stay HTTPS-only.
     No other vendor origin may be added without a new ADR.

7. **Licence class `vendor_user_accepted`.** ADR-0022 continues to govern
   everything Seeky ships or publishes. A runtime that Seeky does not
   redistribute, that the user downloads directly from its vendor, and whose
   terms the user accepts in the app before the download starts, gets the
   licence status `vendor_user_accepted`. Only the NVIDIA CUDA, cuBLAS, cuFFT,
   and cuDNN redistributables named by this ADR may carry it. The app shows
   the vendor's terms (with a link to the vendor's page) and the download size
   before installing, records the acceptance locally with the terms' version,
   and refuses to load a `vendor_user_accepted` file without a recorded
   acceptance for that version (refining SPEC-0012-R30). Nothing about the
   acceptance leaves the machine (P3).

8. **Download and offer (ADR-0025 item 5 unchanged in spirit).** Detecting an
   NVIDIA GPU with a driver that meets the pack's minimum may raise at most one
   dismissible, non-repeating offer. Nothing is downloaded, and no reindex
   starts, without the user's explicit choice in Settings after seeing the
   size, the vendor terms, and the statement that results do not change. The
   pack's download size is reported, not budgeted: D2 does not apply to it
   (ADR-0037 already places hardware-conditional EP libraries outside D2).

9. **Gate for shipping the pack in 1.0** (WP-5.9 report, on the maintainer
   workstation's NVIDIA GPU, measured separately from every locked budget):
   - parity on CUDA passes for the default embedder against its CPU reference
     (SPEC-0005 §4.1 thresholds), and is reported per component for the
     reranker and OCR;
   - indexing throughput on CUDA (passages/s on `sdc-s`) is at least
     **2.0×** the T2 CPU figure measured in the same report, with the 95 % CI;
   - S5 interference ≤ 1.5 with CUDA indexing active; cold start with the
     pack installed and a warm cache within R6 (≤ 3 s);
   - the pack's per-platform download and installed sizes, peak RSS, and peak
     VRAM are reported.
   If the gate fails, the pack still exists in the code but is not offered in
   1.0, through a superseding ADR, never silently.

10. **The PoC CUDA code goes.** The `cuda-poc` feature, its release guard, and
    the CUDA freeze refusal (SPEC-0012-R23/R24) are replaced by the real CUDA
    path above. `Backend::Cuda` in the engine selector resolves to
    `Explicit(Cuda)` instead of a refused provider.

11. **Unchanged:** NPU acceleration stays deferred post-1.0 (ADR-0038
    decisions 2–4); no other GPU vendor or API (DirectML, ROCm, TensorRT
    EP, Vulkan, Metal) ships in 1.0; ADR-0049's "no GPU OCR pack" still
    means no GPU-only OCR *model* — the default OCR model may run on CUDA
    through this pack under decision 3.

## Consequences

- Vision §4 in-scope: "CPU inference everywhere, plus an opt-in NVIDIA CUDA
  acceleration pack"; the first-run download text names NVIDIA's origin for
  the pack. P1–P8 are unchanged.
- SPEC-0012 is revised (v0.5): R23/R24 are replaced by CUDA requirements
  (registration from the asset cache, per-component parity, measured
  selection, power rule, VRAM reporting, vendor-licence acceptance check);
  R9 and R10 are amended for decisions 5 and 8.
- SPEC-0013 is revised (v0.7): a second compile-time origin for
  `vendor_user_accepted` archives, archive-plus-member hashing, member
  extraction with the existing containment rules, a pack that can be
  installed and removed atomically, and the runtime swap to the GPU ORT build.
- SPEC-0014 is revised: the CUDA pack row in Settings (size, vendor terms,
  install/remove, progress, the background-indexing switch), the offer, and
  `en`/`pt` strings; the PoC backend strings that describe a "FP16 Gety
  export" are retired.
- Methodology: GPU results are reported per provider and device and never
  relax a budget; T1 stays CPU-only.
- New work packages: WP-5.8 (CUDA provider), WP-5.9 (CUDA gate report,
  [human: hardware]), WP-6.7 (CUDA pack provisioning), WP-7.10 (Settings UI);
  WP-6.6 adds a clean Windows x64 machine with an NVIDIA GPU.
- Support burden: driver-version mismatches surface as a typed refusal with
  CPU fallback and a troubleshooting entry, never as a search error.
- **Forbidden:** making CUDA the default or required; downloading any NVIDIA
  file without the user's recorded acceptance; publishing NVIDIA files on a
  Seeky release; a GPU-only model or variant in 1.0; mixing vectors that fail
  parity; relaxing a locked budget for a GPU run; claiming a GPU speedup
  without the WP-5.9 report.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep 1.0 CPU-only (ADR-0038 as is) | Maintainer decision: GPU acceleration is wanted in 1.0, and the provider layer already supports it safely |
| Re-host the NVIDIA libraries on the Seeky asset release | Needs an ADR-0022 exception for a proprietary licence and makes the project a redistributor of NVIDIA binaries |
| Ask the user to install CUDA and cuDNN | Fragile versions, breaks asset-cache-only loading (SPEC-0012-R2), poor UX |
| DirectML for every GPU vendor | Windows-only, maintenance-mode API (ADR-0016); the maintainer asked for CUDA |
| TensorRT EP | Larger runtime, per-device engine builds, more parity risk; can follow later through the same pack mechanism with a new ADR |
| GPU quality tier (larger models) in 1.0 | Needs its own bake-off and generation work (ADR-0025 item 6); provider-only acceleration delivers speed without changing results |

## Evidence

- Maintainer decision in session, 2026-11-30 (scope: Windows x64 and Linux
  x64, same models; NVIDIA files fetched from NVIDIA, never re-hosted).
- Provider layer: WP-5.1 (SPEC-0012 R1–R14 Implemented, PR #72, PR #94).
- The 1.0 shipping gate for the pack is the WP-5.9 report (decision 9); no
  speedup is claimed until it is committed.
