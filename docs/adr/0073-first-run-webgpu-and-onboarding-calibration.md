# ADR-0073 — Hardware-conditional WebGPU in first-run provisioning and an onboarding calibration step

- **Status:** Accepted (delegated: llm:mistral-large-4@revision-unavailable, 2026-12-06, ADR-0029; same-model-family limitation, see [Evidence](#evidence))
- **Date:** 2026-12-06
- **Amends:** [ADR-0053](0053-webgpu-replaces-cuda.md) decisions 1 (the pack is
  opt-in from Settings only), 8 (installing the pack is the explicit GPU
  opt-in), and 9 (one pinned source, one normal asset; the pack stays outside
  D2); [ADR-0016](0016-cpu-first-npu-ready-execution.md) decision 3 ("no GPU
  runtime is downloaded by default"); [ADR-0025](0025-automatic-provider-opt-in-gpu-tier-full-speed.md)
  item 5 ("no GPU runtime is downloaded without the user's explicit choice");
  [ADR-0057](0057-webgpu-pack-ships-at-measured-ratio.md) decision 1, whose
  "opt-in exactly as ADR-0053 decisions 3, 7, and 8 describe" no longer
  describes the first-run path. Everything else in those records stands: the
  ADR-0053 platform matrix (decision 4), parity-on-load (decision 6), the
  measured selection rule (decision 7, refined by
  [ADR-0061](0061-speed-test-methodology-and-auto-tie-rule.md)), the 1.0 gate
  (decision 10), ADR-0057's 1.65× ratio and size report, and ADR-0025 items 1,
  3, and 4.
- **Related:** [vision](../product/vision.md) P1, P2, P3, P4, P7;
  [ADR-0011](0011-slim-first-run-provisioning.md) (slim first-run
  provisioning); [ADR-0018](0018-lexical-first-availability.md) (lexical-first
  availability, non-blocking tour); [ADR-0022](0022-permissive-license-gate.md)
  (the WebGPU plugin is MIT and `allowed`); [ADR-0029](0029-autonomous-agent-operation.md)
  (delegated acceptance); [ADR-0037](0037-d2-default-download-350-mb.md)
  decision 2 (hardware-conditional EP libraries stay outside D2);
  [ADR-0042](0042-pinned-asset-manifest-on-github-releases.md) (pinned asset
  origin); [ADR-0056](0056-indexing-batch-window-default.md);
  [ADR-0062](0062-installer-budget-200-mb.md) (D1, unchanged);
  [ADR-0071](0071-memory-footprint-and-pressure-liveness.md) (R3, memory
  pressure relief); [ADR-0072](0072-linux-packages-and-tag-releases.md)
  (published platform matrix);
  [SPEC-0012](../specs/SPEC-0012-execution-providers-and-npu.md) R5, R9, R10,
  R40, R44; [SPEC-0013](../specs/SPEC-0013-provisioning-and-distribution.md);
  [SPEC-0014](../specs/SPEC-0014-desktop-experience.md); plan
  [`2026-12-06-performance-auto-storage-and-bench-hardening`](../plans/2026-12-06-performance-auto-storage-and-bench-hardening/plan.md)
  (decision D2, Wave 6).

## Context

[ADR-0053](0053-webgpu-replaces-cuda.md) makes WebGPU an **opt-in pack**:
`Provisioner::plan` filters `AssetClass::ExecutionProvider` out of the default
first-run set unconditionally, so a fresh install never fetches it. A user
installs it from the **WebGPU provider** card or **Optional packs → Install GPU
pack** in Settings; the **Test speed (CPU vs GPU)** action requires it and says
so when it is missing. `Auto` then selects a provider from measured records.

That leaves the selection rule with nothing to select. `Auto` is the default
policy, but on a new install it has no measurement, `ProviderLayer::ensure_measured`
is never reached from any first-use path, and the pack is not present. The
practical result on a machine with a supported GPU is CPU until the user
discovers an advanced Settings row — no defect is visible, the GPU simply goes
unused, and the achieved acceleration is whatever the committed gate report
measured: **1.6455× indexing throughput**, 95 % CI [1.5397, 1.7071]
([WP-5.11](../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md)).

The forces that must be balanced:

- **P1 (CPU-first)** and **ADR-0053 decision 3**: a GPU is never required and
  never the default, and every locked budget stays defined and verified on
  CPU-only reference hardware. Adding an asset to first-run must therefore
  never delay or block a CPU-only install.
- **ADR-0016 decision 3 / ADR-0025 item 5**: no GPU runtime is downloaded by
  default, and none without the user's explicit choice. This is the decision
  under the most pressure, and this ADR changes it narrowly rather than
  pretending it does not apply (decision 3 below).
- **ADR-0018**: first-run availability is lexical-first and the tour is not a
  blocking wall; search works while assets download.
- **D2 (ADR-0037 decision 2)**: `ep/webgpu/*` is a hardware-conditional
  execution-provider library, so it is outside the 350 MB default-set budget
  and reports its own size. This holds mechanically: `select_default_set`
  counts only `provider == "cpu"` assets, so the D2 verdict is unchanged by
  this ADR. D1, the 200 MB installer budget (ADR-0062), is about what ships
  inside the installer and is untouched.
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

1. **The first-run plan includes the WebGPU pack only on a capable host, and
   only that provider's pack.** `Provisioner::plan` keeps `RerankerModel` and
   every `ExecutionProvider` asset opt-in **except** the asset whose class is
   `ExecutionProvider` **and** whose `provider` is `webgpu`, which it includes
   when, and only when, the target profile reports a supported GPU on a
   published platform. Every other profile plans exactly the CPU set it plans
   today; another accelerator's pack (a future NPU provider) is never planned
   by default.

2. **The capability comes from the platform probe, not from the manifest.**
   `Engine::first_run_profile` adds the token `gpu-webgpu` to
   `TargetProfile::hardware_vendors` when the probe reports at least one GPU
   that the pinned WebGPU provider can run, on Windows x64 or Linux x64 — the
   platforms 1.0 publishes (ADR-0072). No asset's manifest `hardware` block
   participates: every `ep/webgpu/*` entry in the committed manifest has
   `hardware: null`. The probe downloads nothing and never initializes ONNX
   Runtime, so `plan_first_run` still works on a machine where nothing has ever
   been provisioned. macOS arm64 stays offered by ADR-0053 decision 4 and
   SPEC-0012-R40 and is unaffected; no macOS build ships, so first-run on it is
   unreachable until ADR-0072's matrix changes.

3. **The download step is the user's explicit choice, and it itemizes the
   pack.** The onboarding download step already shows the planned set and its
   total bytes and starts only when the user acts. From this ADR, that total
   includes the WebGPU pack and its own byte count, labelled as GPU
   acceleration, and the CPU-only row set is what a CPU-only host shows. This
   is what satisfies ADR-0025 item 5 and amends ADR-0016 decision 3: a GPU
   runtime may be planned by default **only** on a capable host, **only** when
   its presence and size are itemized in the plan the user starts, and **only**
   for the pinned MIT WebGPU provider. A detected GPU is necessary, never
   sufficient, to select a provider for a workload.

4. **The WebGPU download fails open, in the CPU-first direction.**
   Fetching, verifying, or activating the pack must never fail the default set.
   `apply_first_run` applies the CPU set first — runtime, embedder, OCR — and
   then attempts the pack; a failure is a typed refusal recorded in the
   redacted diagnostics log (SPEC-0017) and in the capability state, and the
   call still returns `true` for the completed CPU set. No IPC wire shape
   changes: `apply_first_run` keeps returning `Result<bool, String>`, and the
   refusal is observable through the existing capability and diagnostics
   surfaces. Retrying is a user action in Settings, not a loop, and the next
   start is CPU until the pack is present and valid.

5. **Onboarding gains a `calibrate` step: `welcome → search → download →
   calibrate → folder`.** The step is inserted between the download and the
   folder step, and it is the only place first-run runs the speed test. The
   sequence is **computed per install** (a pure function of the profile, the
   installed pack, and the measurement table), not a fixed constant, so the
   step counter, the footer dots, and Back/Next all derive from the same
   computed list and never show a step that will not be shown.

6. **`calibrate` starts once the download is ready, and is always skippable.**
   Entering the step with `download.ready` true starts the existing
   `benchmark_providers()` in `Auto` mode without a further click, shows
   progress, and always offers an immediate **Skip (use CPU)**, besides the
   tour's existing Back and Close. **Skip means CPU**: it stops the run and
   discards the records that *this run* wrote — restoring the table state
   captured before the run — so `Auto` keeps whatever it had before (CPU on a
   fresh install). Back, Close, an exit, or a failure do the same. A run
   started from Settings keeps its records as today; only the onboarding run is
   an attempt that must complete to count. ADR-0018's "not a blocking wall" is
   unchanged — search stays usable throughout and no step gates the app.

7. **`calibrate` is omitted when it cannot inform anything.** The step is not
   shown when the host is CPU-only or unsupported, when the WebGPU pack is not
   installed and valid, or when a measurement matching the current fingerprint
   already exists. The tour never shows an empty or no-op calibration screen.

8. **The step shows the outcome at capability level, not a verdict about the
   user's hardware.** It states which component roles will use the GPU (query,
   indexing, rerank, OCR) and, where a comparison exists, whether the
   accelerator is faster or "about the same" — the same pure projection the
   Settings speed test uses (`benchmarkRoutingLines`), including the tie wording
   of ADR-0061 decision 3. It shows no scores, no model or variant identifiers,
   and no paths, so it stays inside vision §5.2 ("backend/model internals live
   behind an advanced diagnostics surface") and SPEC-0014's prohibition on
   onboarding carousels: it is one data-dependent screen, shown once.

9. **A measurement counts only for the machine it was taken on.**
   `MeasurementTable::record` matches on the full tuple the existing
   `MeasurementKey` already stores — provider identity, model revision and
   variant, workload, ORT version, device fingerprint, and driver version —
   which is what SPEC-0012-R5 already requires and what the current
   implementation does not do (it matches only provider, revision, variant, and
   workload). Among matching records the newest wins; a `None` component
   matches only `None`. A driver or ONNX Runtime update therefore invalidates
   stale records instead of shadowing fresh ones forever. `measurements.json`
   files written before this ADR still load; only lookup matching tightens.

10. **Advanced diagnostics is live.** **Model & device routing** reflects the
    current state — `ACTIVE`, `READY`, `DISABLED`, `NOT INSTALLED` — after any
    action that can change it (reranking, OCR, provider policy,
    background-GPU switch, pack install or remove, and opening the section),
    and reports a runtime WebGPU→CPU fallback for every role it covers (query,
    indexing, rerank, OCR). A stale startup snapshot is a defect, not a display
    detail.

11. **Nothing else moves.** P1–P8, D1 (200 MB), D2 (350 MB), R1–R6, S1–S6, the
    ADR-0053 platform matrix, the deployed model set, parity-on-load, and the
    ADR-0053 decision 10 gate are unchanged. No new runtime, model, origin, or
    generative feature is introduced (P6, ADR-0019, ADR-0021).

**Forbidden by this ADR:** making WebGPU required or the default; adding the
pack to the installer (D1); counting the pack toward D2; planning any
execution-provider asset other than provider `webgpu` without an explicit user
request; a first-run plan that fails because WebGPU cannot be fetched;
selecting a provider without a current measurement; silently benchmarking while
the user types or indexes; a `calibrate` step that cannot be skipped or closed,
or a Skip that leaves the run's records behind; re-prompting an install that
already finished onboarding; treating a stale measurement record as valid;
reporting a fixed startup routing snapshot as current; probing the GPU during
`plan_first_run` in a way that loads ONNX Runtime or touches the network.

## Consequences

- On a supported-GPU machine, first-run installs the WebGPU pack alongside the
  default set: **Windows x64 43,851,041 B (43.9 MB), Linux x64 17,724,791 B
  (17.7 MB)** — the download and the installed tree are the same size, because
  SPEC-0013-R39/R40 ship one `AssetFile` per platform file with no archive
  extraction. The Windows figure includes `dxcompiler.dll`, `D3D12Core.dll`,
  and the Agility layers. On Windows the first-run screen therefore reports
  about 349 MB against D2's 350 MB; the D2 verdict is unchanged because
  `select_default_set` counts only `provider == "cpu"` assets.
- `Auto` starts from measured per-role selections taken before the first folder
  is added, instead of from an unmeasured table.
- On a CPU-only or unsupported machine, first-run is exactly today's plan, and
  the tour has one fewer step than today rather than a screen that says
  nothing.
- A user who skips calibration keeps today's behavior (CPU until a Settings
  speed test or the next successful calibration). Nothing is silently enabled
  on their behalf, and a discarded run leaves no partial routing behind.
- Support surface grows by one refusal class (WebGPU download or verification
  failure during first-run, fail-open) and by a data-dependent tour step; both
  are observable in diagnostics without user paths or document content.
- `MeasurementTable::record` matching tightens, so an upgrade triggers one
  recalibration instead of running on a record taken on another driver. That is
  the intended cost.
- Spec amendments: SPEC-0012 (calibration lifecycle, fingerprint-keyed record
  matching, live fallback routing; R9's "installing the opt-in pack" and R10's
  "detecting hardware downloads nothing" keep their text and gain a note that
  this ADR's first-run plan is that opt-in and that the probe adds a plan
  line rather than fetching by itself), SPEC-0013 (hardware-conditional WebGPU
  inclusion and fail-open), SPEC-0014 (the `calibrate` step, live Advanced
  Diagnostics refresh, and the download step's itemized GPU line). SPEC-0003,
  SPEC-0005, SPEC-0006, SPEC-0007, SPEC-0009, and SPEC-0010 are amended by the
  same plan for the measurement and single-pass changes it carries, not by this
  ADR.
- **Follow-up work (not authorized by this ADR):** macOS arm64 first-run (needs
  ADR-0072's matrix to change); a first-run offer for the reranker pack.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Silent background auto-benchmark on first query or first indexing | Runs 6–15 s of CPU + WebGPU probes while the user is already typing or indexing: unpredictable RSS/VRAM spikes, S5 latency interference, and provider flips mid-index, with no consenting moment to see the outcome |
| Bundle WebGPU in the installer | Violates D1 (200 MB, ADR-0062) and ships GPU binaries to CPU-only hosts |
| Keep the pack opt-in in Settings only (status quo) | Leaves `Auto` — the default policy — with no measurement on a new install, so a capable GPU is never used unless the user finds an advanced row; the audit's core finding |
| Plan the pack unconditionally, without a GPU probe | Downloads GPU binaries to CPU-only hosts and inflates first-run for users who can never use them; contradicts ADR-0016 decision 3 without the narrow amendment decision 3 makes |
| A separate unchecked-by-default consent checkbox in the download step | The download step already lists the set and its bytes and starts only on the user's action; a second gate on the same action adds a control without adding consent. Decision 3 makes the itemized line the disclosure instead |
| Require calibration before the folder step | Makes first-run a blocking wall and breaks ADR-0018; a speed test is 15–45 s on a weak machine, which is not a mandatory tax on a CPU-only user |
| Hard-fail first-run when the WebGPU download fails | Turns an optional accelerator into an install failure, contradicting P1 and ADR-0053 decision 3 |
| Let a stale measurement record stand after a driver update | Keeps `Auto` comparing a new driver against an old record, which is how a real 1.6455× ratio (ADR-0057) turns into a permanent CPU verdict |
| Keep Skip's records | Then the label is false: the roles finished before the click would route to the GPU the user just declined |
| Show calibration as a percentage verdict per component | A winner in a noisy 2-run comparison is what ADR-0061 removed; the step shows the chosen provider and a direction, and a tie as "about the same" |

## Evidence

- Approved plan decision **D2** (`2026-12-06-performance-auto-storage-and-bench-hardening`,
  maintainer direction, 2026-12-06) and plan decision **D3** (auto-start
  `calibrate` once `download.ready`, with an immediate **Skip (use CPU)**).
- [WP-5.11 gate report](../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md):
  default-embedder parity mean 0.999867 / min 0.999770 against the 0.99
  tolerance; `sdc-s` indexing ratio **1.6455×**, 95 % CI [1.5397, 1.7071];
  S5 interference 1.21 (CPU 1.42); R6 cold start 2.63 s; peak RSS 0.92 GB and
  peak VRAM ≈ 2.0 GiB over baseline; pack sizes Windows 43.9 MB, Linux 17.7 MB,
  macOS 15.4 MB installed.
- [WebGPU probe summary](../benchmarks/results/2026-11-30-webgpu-bekko/summary.md):
  512 tokens batch 1 p95 21.83 ms CPU / 4.21 ms WebGPU; 256 tokens batch 8
  114 passages/s CPU / 962 passages/s WebGPU. Model-level numbers, not the
  gate; this ADR claims no speedup of its own.
- Pack sizes as committed in `crates/seeky-provision/manifests/stable.json`:
  `ep/webgpu/0.6.0-windows-x64` 43,851,041 B, `ep/webgpu/0.6.0-linux-x64`
  17,724,791 B, `ep/webgpu/0.6.0-macos-arm64` 15,361,663 B; all MIT,
  `allowed`, `hardware: null`.
- Code at the time of writing: `Provisioner::plan`
  (`crates/seeky-provision/src/provision.rs`) filtered
  `AssetClass::ExecutionProvider | AssetClass::RerankerModel` out of the
  default set unconditionally; `Engine::first_run_profile`
  (`crates/seeky-engine/src/engine.rs`) passed `hardware_vendors: Vec::new()`;
  `ONBOARDING_STEPS` (`apps/desktop/src/onboarding/onboarding.ts`) was
  `welcome, search, download, folder` and the footer dots derived from it;
  `ProviderLayer::ensure_measured` (`crates/seeky-infer/src/provider/mod.rs`)
  has no production caller; `MeasurementTable::record`
  (`crates/seeky-core/src/provider.rs`) matched four of the seven tuple fields;
  `benchmark_providers` records per component as the run proceeds
  (`crates/seeky-infer/src/benchmark.rs`).
- **Delegated acceptance review** (ADR-0029): a separate session reviewed this
  record against the vision, ADRs, specs, and code before acceptance and found
  six blocking defects in the first draft — the unamended ADR-0016
  decision 3 / ADR-0025 item 5, an understated pack size, a wrong platform
  statement, a non-existent manifest gating mechanism, a false Skip exit-state
  claim, and a non-conforming status line. All six are fixed in this revision;
  the reviewer's remaining suggestions are folded into decisions 8, 9, and 11
  and the Consequences section. The reviewer shares this author's model family,
  which ADR-0029 allows only with that limitation recorded; a human maintainer
  remains the final acceptance authority, and the verdict and findings are
  carried in the plan branch's pull request.
