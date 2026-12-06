# ADR-0073 — Hardware-conditional WebGPU in first-run provisioning and an onboarding calibration step

- **Status:** Accepted (2026-12-06, implementing approved plan decision D2;
  delegated review recorded under [ADR-0029](0029-autonomous-agent-operation.md))
- **Date:** 2026-12-06
- **Amends:** [ADR-0053](0053-webgpu-replaces-cuda.md) decisions 1 (the pack is
  opt-in from Settings), 8 (installing the pack is the explicit GPU opt-in),
  and 9 (one pinned source, one normal asset; the pack stays outside D2). The
  platform matrix (decision 4), parity-on-load (decision 6), the measured
  selection rule (decision 7, refined by
  [ADR-0061](0061-speed-test-methodology-and-auto-tie-rule.md)), and the 1.0
  gate (decision 10) are unchanged.
- **Related:** [vision](../product/vision.md) P1, P2, P3, P4, P7;
  [ADR-0011](0011-slim-first-run-provisioning.md) (slim first-run
  provisioning); [ADR-0018](0018-lexical-first-availability.md) (lexical-first
  availability, non-blocking tour); [ADR-0022](0022-permissive-license-gate.md)
  (the WebGPU plugin is MIT and `allowed`); [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md)
  items 1 and 3; [ADR-0037](0037-d2-default-download-350-mb.md) decision 2
  (hardware-conditional EP libraries stay outside D2);
  [ADR-0056](0056-indexing-batch-window-default.md);
  [ADR-0057](0057-webgpu-pack-ships-at-measured-ratio.md);
  [ADR-0062](0062-installer-budget-200-mb.md) (D1, unchanged);
  [ADR-0064](0064-memory-pressure-relief.md) and
  [ADR-0071](0071-memory-footprint-and-pressure-liveness.md) (R3, memory
  pressure relief);
  [SPEC-0012](../specs/SPEC-0012-execution-providers-and-npu.md),
  [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md),
  [SPEC-0014](../specs/SPEC-0014-desktop-experience.md); plan
  [`2026-12-06-performance-auto-storage-and-bench-hardening`](../plans/2026-12-06-performance-auto-storage-and-bench-hardening/plan.md)
  (decision D2, Wave 6).

## Context

[ADR-0053](0053-webgpu-replaces-cuda.md) makes WebGPU an **opt-in pack**:
`Provisioner::plan` filters `AssetClass::ExecutionProvider` out of the default
first-run set unconditionally, so a fresh install never fetches it, and the
pack is installed only when a user finds **Settings → Test speed (CPU vs GPU)**
and asks for it. `Auto` then selects a provider from measured records.

That leaves the selection rule with nothing to select. `Auto` is the default
policy, but on a new install it has no measurement, `ProviderLayer::ensure_measured`
is never reached from any first-use path, and the pack is not present. The
practical result on a machine with a supported GPU is CPU until the user
discovers an advanced Settings row — no defect is visible, the GPU simply goes
unused. Measured on the maintainer's workstation during the audit that produced
this plan, the WebGPU pack's own probe numbers (ADR-0053 context table) show
512-token batch-1 latency of 4.21 ms against 21.83 ms on CPU, so the unused
path is a real, not a marginal, loss.

The forces that must be balanced:

- **P1 (CPU-first)** and **ADR-0053 decision 3**: a GPU is never required and
  never the default, and every locked budget stays defined and verified on
  CPU-only reference hardware. Adding a download to first-run must therefore
  never delay or block a CPU-only install.
- **ADR-0018**: first-run availability is lexical-first and the tour is not a
  blocking wall; search works while assets download.
- **D2 (ADR-0037 decision 2)**: `ep/webgpu/*` is a hardware-conditional
  execution-provider library, so it is outside the 350 MB default-set budget
  and reports its own size. D1, the 200 MB installer budget (ADR-0062), is
  about what ships inside the installer and is untouched by a download.
- **ADR-0053 decision 9**: one pinned source (the `assets-<manifest_id>`
  release, ADR-0042), content-addressed and licence-gated; no second origin, no
  vendor acceptance.
- **ADR-0061**: `Auto` moves work to an accelerator only on a measured median
  that beats CPU by `providers.auto_min_improvement` with non-overlapping
  interquartile ranges; a tie keeps CPU.

The plan's approved decision **D2** resolves the tension: fetch the small MIT
plugin during first-run setup when the host can use it, and run the existing
speed test in an explicit, skippable onboarding step **before** the user adds
their first folder, so `Auto` starts from real measurements on an idle machine
instead of from silent background probing during typing or indexing.

## Decision

1. **The first-run plan includes the WebGPU pack only on a capable host.** When
   the host platform is one ADR-0053 decision 4 offers for 1.0 (Windows x64,
   Linux x64) **and** a supported GPU is detected, the first-run plan carries
   the platform-matching `ep/webgpu/*` asset in addition to the default CPU set.
   On any other host the plan is byte-for-byte the CPU-only plan it is today.
   The pack remains a hardware-conditional companion asset outside D2
   (ADR-0037 decision 2) and reports its own sizes. D1 (ADR-0062) is unaffected:
   nothing new is bundled into the installer.

2. **Detection is a probe that downloads nothing and loads no runtime.** The
   decision uses the existing platform/GPU probe information, never initializes
   ONNX Runtime, and never performs network I/O. `plan_first_run` must keep
   working on a machine where nothing has ever been provisioned (the plan, not
   the probe, is what installs the runtime).

3. **A detected GPU is necessary, never sufficient.** Presence of a GPU adds the
   asset to the plan; it never selects WebGPU for a workload. Selection stays
   ADR-0053 decision 7 and ADR-0061: measured, per component, tie keeps CPU,
   parity-on-load still refuses a component that fails. Installing the pack is
   still the explicit GPU opt-in of ADR-0025 item 3 (ADR-0053 decision 8), and
   the AC-power rule for background indexing is unchanged.

4. **The WebGPU download fails open, in the CPU-first direction.** Fetching,
   verifying, or activating the pack must never fail the default set. The CPU
   runtime, embedder, and OCR assets are planned, downloaded, and activated
   independently of it; a WebGPU failure is a typed, logged refusal and the
   install completes as a CPU install. `apply_first_run` reports the refusal and
   returns success for the CPU set. Retrying is a user action in Settings, not a
   loop, and the next start is CPU until the pack is present and valid.

5. **Onboarding gains a `calibrate` step: `welcome → search → download →
   calibrate → folder`.** The step is inserted between the download and the
   folder step, and it is the only place first-run runs the speed test.

6. **`calibrate` starts once the download is ready, and is always skippable.**
   Entering the step with `download.ready` true starts the existing
   `benchmark_providers()` in `Auto` mode without a further click, shows
   progress, and always offers an immediate **Skip (use CPU)**, besides the
   tour's existing Back and Close. Leaving the step by Skip, Back, or Close, a
   failure, or an app exit leaves `Auto` with no measurement, which selects CPU:
   the same state as today. ADR-0018's "not a blocking wall" is unchanged —
   search stays usable throughout and no step gates the app.

7. **`calibrate` is omitted when it cannot inform anything.** The step is not
   shown when the host is CPU-only or unsupported, when the WebGPU pack is not
   installed and valid, or when a measurement matching the current fingerprint
   already exists. The step sequence is therefore data-dependent, and the tour
   never shows an empty or no-op calibration screen.

8. **The step shows the measured per-role outcome, not a verdict about the
   user's hardware.** It renders the same pure projection the Settings speed
   test uses (`benchmarkRoutingLines`): one row per role (query, indexing,
   rerank, OCR) with the chosen provider and the measured difference, so the
   user sees what `Auto` will do before the first folder is indexed. A tie is
   shown as "about the same" (ADR-0061 decision 3), never as a winner.

9. **A measurement counts only for the machine it was taken on.** A stored
   record is usable only when its `(ort_version, device_fingerprint,
   driver_version)` matches the current host, and among matches the newest
   wins. A driver or ONNX Runtime update therefore invalidates stale records
   instead of shadowing fresh ones forever. `measurements.json` files written
   before this ADR still load; only lookup matching tightens.

10. **Advanced diagnostics is live.** **Model & device routing** reflects the
    current state — `ACTIVE`, `READY`, `DISABLED` — after any action that can
    change it (reranking, OCR, provider policy, background-GPU switch, pack
    install or remove, and opening the section), and reports a runtime
    WebGPU→CPU fallback for every role it covers (query, indexing, rerank,
    OCR). A stale startup snapshot is a defect, not a display detail.

11. **Nothing else moves.** P1–P8, D1 (200 MB), D2 (350 MB), R1–R3, S1–S6,
    the ADR-0053 platform matrix, the deployed model set, and the ADR-0053
    decision 10 gate are unchanged. No new runtime, model, origin, or
    generative feature is introduced (P6, ADR-0019, ADR-0021).

**Forbidden by this ADR:** making WebGPU required or the default; adding the
pack to the installer (D1); counting the pack toward D2; a first-run plan that
fails because WebGPU cannot be fetched; selecting a provider without a current
measurement; silently benchmarking while the user types or indexes; a
`calibrate` step that cannot be skipped or closed; re-prompting an install that
already finished onboarding; treating a stale measurement record as valid;
reporting a fixed startup routing snapshot as current; probing the GPU during
`plan_first_run` in a way that loads ONNX Runtime or touches the network.

## Consequences

- On a supported-GPU machine, first-run installs the WebGPU pack alongside the
  default set (Windows x64 archive about 18.1 MB, Linux x64 about 7.2 MB;
  installed Windows tree larger because of DXC and the Agility files), and
  `Auto` starts from measured per-role selections taken before the first folder
  is added.
- On a CPU-only or unsupported machine, first-run is exactly today's plan and
  the tour is exactly today's tour minus a step it would have skipped anyway.
- First-run download grows by the pack size **only** on capable hosts; D2 is
  unchanged because the pack stays outside it.
- A user who skips calibration keeps today's behavior (CPU until a Settings
  speed test). Nothing is silently enabled on their behalf.
- Support surface grows by one refusal class (WebGPU download/verify failure
  during first-run, fail-open) and by a data-dependent tour step; both are
  observable in diagnostics without user paths or document content (SPEC-0017).
- `MeasurementTable::record` matching tightens, so an upgrade triggers one
  recalibration instead of running on a record taken on another driver. That is
  the intended cost.
- Spec amendments: SPEC-0012 (calibration lifecycle, fingerprint-keyed record
  matching, live fallback routing), SPEC-0013 (hardware-conditional WebGPU
  inclusion, fail-open), SPEC-0014 (the `calibrate` step and live Advanced
  Diagnostics refresh). SPEC-0003, SPEC-0005, SPEC-0006, SPEC-0007, SPEC-0009,
  and SPEC-0010 are amended by the same plan for the measurement and
  single-pass changes it carries, not by this ADR.
- **Follow-up work (not authorized by this ADR):** extending the offered matrix
  to macOS arm64 is an ADR-0053 decision 4 platform-matrix update and stays out
  of 1.0 while macOS is outside the public release matrix (ADR-0072); a
  first-run offer for the reranker pack remains out of scope.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Silent background auto-benchmark on first query or first indexing | Runs 6–15 s of CPU + WebGPU probes while the user is already typing or indexing: unpredictable RSS/VRAM spikes, S5 latency interference, and provider flips mid-index, with no consenting moment to see the outcome |
| Bundle WebGPU in the installer | Violates D1 (200 MB, ADR-0062) and ships GPU binaries to CPU-only hosts |
| Keep the pack opt-in in Settings only (status quo) | Leaves `Auto` — the default policy — with no measurement on a new install, so a capable GPU is never used unless the user finds an advanced row; the audit's core finding |
| Add the pack to the plan unconditionally, without a GPU probe | Downloads GPU binaries to CPU-only hosts and inflates first-run for users who can never use them |
| Require calibration before the folder step | Makes first-run a blocking wall and breaks ADR-0018; a speed test is 15–45 s on a weak machine, which is not a mandatory tax on a CPU-only user |
| Hard-fail first-run when the WebGPU download fails | Turns an optional accelerator into an install failure, contradicting P1 and ADR-0053 decision 3 |
| Let a stale measurement record stand after a driver update | Keeps `Auto` comparing a new driver against an old record, which is how a real 1.65× ratio (ADR-0057) turns into a permanent CPU verdict |
| Show calibration as a percentage verdict per component | A winner in a noisy 2-run comparison is what ADR-0061 removed; the step shows the chosen provider and the measured difference, and a tie as "about the same" |

## Evidence

- Approved plan decision **D2** (`2026-12-06-performance-auto-storage-and-bench-hardening`,
  maintainer direction, 2026-12-06) and plan decision **D3** (auto-start
  `calibrate` once `download.ready`, with an immediate **Skip (use CPU)**).
- Code at the time of writing: `Provisioner::plan`
  (`crates/seeky-provision/src/provision.rs`) filters
  `AssetClass::ExecutionProvider | AssetClass::RerankerModel` out of the default
  set unconditionally; `Engine::first_run_profile`
  (`crates/seeky-engine/src/engine.rs`) passes `hardware_vendors: Vec::new()`,
  though `TargetProfile::hardware_vendors`
  (`crates/seeky-provision/src/selection.rs`) already matches an asset's
  `hardware.vendor` case-insensitively — the mechanism this ADR relies on;
  `ONBOARDING_STEPS` (`apps/desktop/src/onboarding/onboarding.ts`) is
  `welcome, search, download, folder`; `ProviderLayer::ensure_measured`
  (`crates/seeky-infer/src/provider/mod.rs`) has no production caller.
- ADR-0053's measured probe table on the maintainer workstation (RTX 3090,
  ONNX Runtime 1.32.0, WebGPU plugin 0.6.0): parity min cosine 0.999770 against
  the 0.99 threshold; 512 tokens batch 1 p95 21.83 ms CPU / 4.21 ms WebGPU;
  256 tokens batch 8 114 passages/s CPU / 962 passages/s WebGPU; plugin archive
  18.1 MB Windows x64 / 7.2 MB Linux x64. These are model-level measurements,
  not the ADR-0053 decision 10 gate, and this ADR claims no speedup.
- Pack sizes as committed in `crates/seeky-provision/manifests/stable.json`
  (`ep/webgpu/0.6.0`: Windows x64 runtime library 14,026,040 B plus
  `dxcompiler.dll` 17,986,360 B, `D3D12Core.dll` 5,814,072 B and the layers DLL;
  Linux x64 runtime library 17,387,560 B; both MIT, `allowed`).
- Delegated acceptance review per ADR-0029 is recorded with this ADR's commit;
  the review was performed in a separate session from the one that wrote the
  code that depends on it, with the same-model-family limitation noted there.
