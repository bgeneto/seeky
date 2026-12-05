# Complete provider routing, model assignment, and GPU diagnostics

- **Status:** done
- **Owner:** llm:gemini
- **Approved:** maintainer, 2026-12-05
- **Updated:** 2026-12-05
- **Branch:** plan/2026-12-05-provider-routing-and-gpu-diagnostics
- **Records:** SPEC-0012 (R61, R62), SPEC-0014 (R103, R104)

## Current state

- **Next:** Done — ready for PR review/merge and manual `tauri dev` check queued in `docs/plans/maintainer-queue.md`.
- **Work in progress:** none
- **Verify before continuing:** `cargo test --workspace && cd apps/desktop && npm run test:unit`
- **Notes for the next agent:** All three waves implemented and verified green. Manual desktop verification in both themes and en/pt (including multi-GPU display) is queued in `docs/plans/maintainer-queue.md`.

## Context and goal

Clicking **Test speed (CPU vs GPU)** in Settings and opening **Settings > Advanced diagnostics** currently leave the user unable to see the full execution picture:

1. **Speed-test summary (`apps/desktop/src/settings/SettingsView.tsx:376-423`, `providers.ts:79-153`):**
   - Shows only an aggregate headline (`WebGPU was 238% faster overall`), `Text model speed test — Query: CPU · Indexing: WebGPU`, and chips for other benchmarked components (e.g., `OCR: GPU +12%`).
   - Does **not** name the actual model IDs tested, does **not** report components that were skipped because they are disabled or not installed (e.g., Reranker disabled vs not installed, OCR disabled), does **not** show which provider was actually selected for each component/workload under the active policy, and does **not** name which GPU device was tested.
2. **Advanced diagnostics (`apps/desktop/src/settings/SettingsView.tsx:1000-1156`, `diagnostics.ts:229-481`):**
   - Derives the "Chosen" list solely from retained `ProviderSelected` events. Components that are disabled, not installed, or not yet lazily loaded (such as Reranker or OCR before first use) are absent rather than explicitly reported as disabled, not installed, or ready on CPU/GPU.
   - Displays opaque provider IDs (`webgpu/native/0`) instead of identifying the physical GPU (adapter name, vendor, discrete vs integrated, device index), which is especially unclear on multi-GPU systems (e.g., integrated + discrete GPU).
3. **Platform GPU enumeration (`crates/seeky-infer/src/provider/probe.rs:88-90`, `crates/seeky-core/src/provider.rs:125-132`):**
   - `PlatformProbe::gpus()` returns `None` on all platforms, leaving `HardwareProfile.gpus` empty and `ProbeField::Gpu` missing.
   - `GpuInfo` lacks a `device_name` field (unlike `NpuInfo`, which already carries `device_name`), so even when populated it cannot name the GPU adapter.

**Goal:** Both the post-benchmark speed-test summary and **Settings > Advanced diagnostics** report the complete, truthful execution picture from the engine: every neural role (**Query embedding**, **Indexing embedding**, **Reranking**, **OCR**) with its state (active / ready / disabled / not installed), model ID and variant, assigned provider (CPU vs WebGPU), and — when using or detecting GPUs — the exact GPU name, vendor, discrete/integrated class, and device index (listing all detected GPUs and marking which one WebGPU targets on multi-GPU machines).

## Scope and non-scope

- **In scope:**
  - Add optional `device_name: Option<String>` (with `#[serde(default, skip_serializing_if = "Option::is_none")]` for backwards compatibility) to `GpuInfo` in `seeky-core`.
  - Implement bounded, in-process platform GPU enumeration in `seeky-infer`'s `PlatformProbe::gpus()`:
    - Windows: DXGI (`IDXGIFactory6::EnumAdapterByGpuPreference` with `DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE`, falling back to `IDXGIFactory1::EnumAdapters1`, skipping software/WARP adapters), matching Dawn's `high-performance` ordering, using the `windows` crate already in the workspace lock (`MIT OR Apache-2.0`).
    - Linux: read-only sysfs `/sys/class/drm/card*/device/{vendor,device,boot_vga}` enumeration (zero new dependencies).
    - macOS: Apple Silicon unified GPU metadata (or graceful `None` fallback when unavailable).
  - Add a path-free `ComponentRouting` / `ComponentStatus` diagnostics summary on `Engine` (covering `query_embedding`, `indexing_embedding`, `reranking`, `ocr`): state (`active` / `ready` / `disabled` / `not_installed`), `model_id`, `variant_id`, selected `ProviderId`, and resolved `GpuInfo` when on GPU.
  - Enrich `ProviderBenchmarkReport` and `ComponentBenchmarkResult` with additive, backwards-compatible fields (`model_id`, `gpu_device`, and post-benchmark `routing` snapshot) so the speed-test UI shows every component's model, status, speedup/verdict, and actual selected target (CPU vs named GPU).
  - Expose `hardware` (detected GPUs) and `routing` (all four component roles) in `get_provider_diagnostics` (`ProviderDiagnosticsView`) and in `Copy diagnostics` (`apps/desktop/src-tauri/src/diagnostics.rs`).
  - Update **Settings > Compute backend** (speed-test result summary) and **Settings > Advanced diagnostics** (new "Model & device routing" + "Detected GPUs" subsections alongside existing provider cards and speed tables), with full `en` and `pt` i18n parity and both themes.
  - Amend `SPEC-0012` and `SPEC-0014` for the new fields and UI contract.
- **Not in scope:**
  - Manual GPU adapter picker UI (selecting a non-default GPU index in Settings); 1.0 continues to use Dawn's `high-performance` adapter (`device_index: 0`). A future plan can add adapter selection once GPUs are enumerated and displayed.
  - NPU enumeration or NPU selection (deferred per ADR-0038).
  - Changing the speed-test measurement methodology, IQR tie rule (ADR-0061), or `Auto` selection thresholds.

## Approach and rejected alternatives

- **Approach:**
  1. **Additive, backwards-compatible wire types in `seeky-core`:**
     - `GpuInfo`: add `#[serde(default, skip_serializing_if = "Option::is_none")] pub device_name: Option<String>` and `#[serde(default, skip_serializing_if = "Option::is_none")] pub driver_version: Option<String>`. Existing JSON fixtures without these fields still deserialize.
     - New `ComponentRole` (`QueryEmbedding`, `IndexingEmbedding`, `Reranking`, `Ocr`), `ComponentStatus` (`Active`, `Ready`, `Disabled`, `NotInstalled`), and `ComponentRoutingEntry` (`role`, `status`, `model_id`, `variant_id`, `provider`, `gpu_device`, `reason`).
     - `ComponentBenchmarkResult`: add `#[serde(default, skip_serializing_if = "Option::is_none")] pub model_id: Option<String>`.
     - `ProviderBenchmarkReport`: add `#[serde(default, skip_serializing_if = "Option::is_none")] pub gpu_device: Option<GpuInfo>` and `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub routing: Vec<ComponentRoutingEntry>`.
  2. **Engine routing snapshot (`Engine::component_routing(&self) -> Vec<ComponentRoutingEntry>`):**
     - Reads the actual live/effective state for all 4 roles without triggering model downloads or heavy loads:
       - `QueryEmbedding` & `IndexingEmbedding`: inspect active embedder descriptor (or resolve `Auto`/explicit policy from `ProviderRegistry` + measurement table if not yet loaded) so both query and indexing show their model ID, variant, and effective provider + GPU device.
       - `Reranking`: reports `NotInstalled` if no reranker pack dir, `Disabled` if installed but `reranking_enabled() == false`, or `Active`/`Ready` with model ID, variant, and resolved provider + GPU device if enabled.
       - `Ocr`: reports `NotInstalled` if no OCR pack dir, `Disabled` if `ocr_enabled() == false`, or `Active`/`Ready` with model ID, variant, and resolved provider + GPU device if enabled.
     - Resolves `ProviderId` with `kind == WebGpu` against `hardware.gpus` by `device_index` (falling back to index 0 / high-performance GPU) to attach the matching `GpuInfo`.
  3. **Tauri projection & UI:**
     - `ProviderDiagnosticsView` adds `gpus: Vec<GpuInfo>` and `routing: Vec<ComponentRoutingEntry>` (keeping `schema_version`, `first_seq`, `events`, `providers` unchanged so schema 1/2 consumers remain compatible).
     - `SettingsView` speed-test summary displays the headline, the GPU device tested (when known), and a compact per-role list showing model ID + selected target (CPU vs GPU name) + speedup/verdict or Disabled/Not installed status.
     - `SettingsView` Advanced diagnostics displays:
       - **Model & device routing** table (Role, Status, Model, Target device) for Query embedding, Indexing embedding, Reranking, and OCR.
       - **Detected GPUs** list (Index, Name, Vendor, Discrete/Integrated, marked "Selected for WebGPU" on the active adapter index when multiple GPUs are present).
       - Existing Provider cards (now showing resolved GPU name & driver version where available) and Measured speed tables.

- **Rejected alternatives:**
  - *Deriving disabled/unloaded components in TypeScript from `capabilities`, `rerankingEnabled`, `ocrEnabled`, and `ProviderSelected` events:* Violates `AGENTS.md` §6 ("no business logic in the UI; all data through engine commands/channels") and cannot know the model ID or resolved `Auto` provider for an unloaded component.
  - *Adding `wgpu` or `nvml` to enumerate GPUs:* Heavy new dependency, larger binary, and vendor-specific. DXGI via the already-vendored `windows` 0.62 crate on Windows and sysfs on Linux add zero new crates and match Dawn's D3D12/Vulkan enumeration.
  - *Bumping `PROVIDER_DIAGNOSTICS_SCHEMA_VERSION` to 3:* Unnecessary because the event stream (`ProviderEvent`) itself is unchanged; the new fields live on `ProviderDiagnosticsView` (the command read) and optional `#[serde(default)]` fields on `GpuInfo` / `ProviderBenchmarkReport`.

## Waves

### Wave 1 — Specs, core types, and platform GPU enumeration

- [x] S1.1 Amend `SPEC-0012` and `SPEC-0014` for `GpuInfo.device_name`, `ComponentRoutingEntry`, enriched `ProviderBenchmarkReport`, and the Advanced Diagnostics / speed-test UI contract (draft amendment + delegated review).
- [x] S1.2 Extend `GpuInfo` (`device_name`, `driver_version`), add `ComponentRole`, `ComponentStatus`, `ComponentRoutingEntry`, and add optional `model_id` / `gpu_device` / `routing` fields to `ProviderBenchmarkReport` in `crates/seeky-core/src/provider.rs` with backwards-compatibility serde tests.
- [x] S1.3 Implement bounded platform GPU enumeration in `crates/seeky-infer/src/provider/probe.rs` (Windows DXGI high-performance ordering skipping WARP; Linux `/sys/class/drm` sysfs parser; macOS Apple Silicon fallback) and populate GPU driver/name on `ProviderAvailability` / `HardwareProfile`.

**Acceptance:** `HardwareProfile.gpus` lists all physical GPUs with vendor, discrete/integrated flag, device index, and public device name (no serials/paths); existing serialized `GpuInfo` and `ProviderBenchmarkReport` JSON still deserialize cleanly; `spec_tests.py --check` passes.
**Tests:** `gpu_info_deserializes_without_optional_name_and_driver`, `benchmark_report_deserializes_legacy_payload_without_routing`, `dxgi_adapter_filter_skips_software_and_orders_high_performance` (unit, platform-independent logic), `linux_drm_parser_classifies_discrete_and_integrated_gpus`.

### Wave 2 — Engine component routing & enriched benchmark report

- [x] S2.1 Implement `Engine::component_routing(&self) -> Vec<ComponentRoutingEntry>` in `crates/seeky-engine/src/engine.rs` reporting Query embedding, Indexing embedding, Reranking (active/ready/disabled/not installed), and OCR (active/ready/disabled/not installed) with model ID, variant, effective provider, and resolved `GpuInfo`.
- [x] S2.2 Populate `model_id` on each `ComponentBenchmarkResult`, `gpu_device` and post-benchmark `routing` on `ProviderBenchmarkReport` in `crates/seeky-infer/src/benchmark.rs` and `crates/seeky-engine/src/engine.rs`.
- [x] S2.3 Expose `gpus` and `routing` on `ProviderDiagnosticsView` in `apps/desktop/src-tauri/src/projections.rs`, and include GPU names and component routing in `apps/desktop/src-tauri/src/diagnostics.rs` (startup record & Copy diagnostics).

**Acceptance:** `Engine::component_routing()` always returns all four roles accurately across all combinations of installed/uninstalled, enabled/disabled, CPU/WebGPU/Auto, and single/multi-GPU profiles; `benchmark_providers()` returns model IDs, tested GPU device, and post-benchmark routing; no user paths or secrets appear in diagnostics or logs.
**Tests:** `component_routing_reports_disabled_and_not_installed_reranker_and_ocr`, `component_routing_resolves_multi_gpu_device_for_webgpu_workloads`, `benchmark_report_includes_model_ids_gpu_device_and_routing`, `diagnostics_projection_includes_gpus_and_routing`, `startup_and_copy_diagnostics_include_gpu_names_without_paths`.

### Wave 3 — Desktop UI (Speed test summary + Advanced diagnostics) & i18n

- [x] S3.1 Update TypeScript API types (`apps/desktop/src/api/types.ts`) and pure view-model projections (`apps/desktop/src/settings/providers.ts`, `apps/desktop/src/settings/diagnostics.ts`) for per-role routing, multi-GPU display, and enriched speed-test breakdown.
- [x] S3.2 Update `apps/desktop/src/settings/SettingsView.tsx`, stylesheets, and `en.json` / `pt.json` catalogs to render the complete speed-test breakdown (model IDs, CPU vs named GPU selection, disabled/not-installed components) and the **Model & device routing** and **Detected GPUs** sections in **Settings > Advanced diagnostics**.
- [x] S3.3 Queue manual desktop verification (both themes × en/pt, single- and multi-GPU display, speed-test click) in `docs/plans/maintainer-queue.md` and run the full green suite (`AGENTS.md` §5).

**Acceptance:** Clicking **Test speed (CPU vs GPU)** clearly shows every component's model, its speed result or disabled/not-installed state, and whether it runs on CPU or a named GPU; **Settings > Advanced diagnostics** shows all four roles (Query embedding, Indexing embedding, Reranking, OCR), their status, model ID, target device (CPU or specific GPU), and all detected GPUs on multi-GPU machines; `npm run build`, `test:unit`, `theme:check`, `i18n:check`, and `cargo test --workspace` all pass.
**Tests:** `speed_test_summary_shows_models_selected_targets_and_disabled_components`, `advanced_diagnostics_renders_all_four_roles_and_multi_gpu_list`, `advanced_diagnostics_reports_disabled_reranker_and_ocr_explicitly`, `provider_routing_labels_match_en_and_pt_catalogs`.

## Affected files and modules

- `docs/specs/SPEC-0012-execution-providers-and-npu.md`
- `docs/specs/SPEC-0014-desktop-experience.md`
- `crates/seeky-core/src/provider.rs` (public contract: `GpuInfo`, `ComponentRoutingEntry`, `ProviderBenchmarkReport`)
- `crates/seeky-infer/Cargo.toml` (target-gated `windows` DXGI feature on Windows; already in workspace lock)
- `crates/seeky-infer/src/provider/probe.rs`
- `crates/seeky-infer/src/provider/mod.rs`
- `crates/seeky-infer/src/benchmark.rs`
- `crates/seeky-engine/src/engine.rs` (public contract: `Engine::component_routing`)
- `apps/desktop/src-tauri/src/projections.rs` (public contract: `ProviderDiagnosticsView`)
- `apps/desktop/src-tauri/src/diagnostics.rs`
- `apps/desktop/src/api/types.ts` (public contract: TypeScript IPC types)
- `apps/desktop/src/settings/providers.ts`
- `apps/desktop/src/settings/diagnostics.ts`
- `apps/desktop/src/settings/SettingsView.tsx`
- `apps/desktop/src/styles/` (diagnostic table/badge styles, strictly two themes)
- `apps/desktop/src/i18n/locales/en.json`, `apps/desktop/src/i18n/locales/pt.json`
- `apps/desktop/tests/unit/` (unit tests for view models and `SettingsView`)

## Risks and rollback

- **Risk:** DXGI enumeration on headless Windows CI runners (no hardware GPU, only Microsoft Basic Render Driver / WARP) could return an empty list or hang.
  - **Mitigation:** Skip `DXGI_ADAPTER_FLAG_SOFTWARE` adapters explicitly, run inside `ProbeBudget` (250 ms per field), and treat empty list vs `None` cleanly so WebGPU refusal logic (`WebGpuLoader::probe`) does not falsely break on machines with only an unknown probe. Verify `WebGpuLoader::probe` behavior when DXGI succeeds with 0 hardware GPUs vs fails.
- **Risk:** Adapter index order between DXGI `EnumAdapterByGpuPreference(HIGH_PERFORMANCE)` and Dawn's internal WebGPU adapter list could differ on exotic multi-GPU setups.
  - **Mitigation:** Both use DXGI `HIGH_PERFORMANCE` preference on Windows D3D12; display the detected GPUs ordered by high-performance preference with a clear label ("Default WebGPU adapter") rather than claiming an unverified runtime handle when WebGPU has not yet loaded.
- **Rollback:** All schema additions are optional (`#[serde(default)]`); reverting the plan branch cleanly restores the prior payloads and UI with no database migration or persisted-file breakage.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Should the speed-test summary card show disabled/not-installed components inline (e.g., `Reranker: disabled`), or keep the speed-test card focused on tested/active components and put disabled/not-installed components in Advanced Diagnostics? | A: Show all 4 roles concisely on both; B: Show active/tested on speed-test card + link to Advanced Diagnostics for full table | A (concise one-line status per role on speed-test card, full table + GPU list in Advanced Diagnostics) | Wave 3 |

## Decisions

### D1 — Speed-test card vs Advanced Diagnostics scope (2026-12-05)

- **Decision:** Option A — show a concise inline status for disabled/not-installed roles on the speed-test card (alongside tested models and their CPU/GPU selection) and the full per-role routing table plus detected GPU list in **Settings > Advanced diagnostics**.
- **Rationale:** Maintainer direction upon approving the plan.

## Log

- 2026-12-05: S3.3 completed & plan marked done — full green suite passed (`cargo fmt`, `cargo clippy` with and without `hw-tests`, `cargo test --workspace`, `cargo deny check`, `spec_tests --check`, `plan_status --check`, frontend build/format/theme/i18n and 475/475 unit tests); `CHANGELOG.md` updated and manual desktop check queued in `maintainer-queue.md`.
- 2026-12-05: S3.1 & S3.2 completed — TypeScript types, pure view models, speed-test inline per-role routing summary, Advanced Diagnostics Model & device routing table + Detected GPUs list, en/pt catalogs, CSS, and 4 unit tests passing; SPEC-0014-R103/R104 Implemented.
- 2026-12-05: S2.3 completed — `ProviderDiagnosticsView` exposes `gpus` and `routing`; startup/Copy diagnostics include GPU names; 5/5 `seeky-desktop` diagnostics tests passing.
- 2026-12-05: S2.2 completed — `ProviderBenchmarkReport` carries per-component `model_id`, tested `gpu_device`, and post-benchmark `routing`; SPEC-0012-R62 Implemented.
- 2026-12-05: S2.1 completed — `Engine::component_routing()` reports all 4 roles (Active/Ready/Disabled/NotInstalled, model ID, variant, effective provider, resolved GPU) with 2 unit tests passing.
- 2026-12-05: S1.3 completed — bounded platform GPU enumeration (Windows DXGI `HIGH_PERFORMANCE` skipping WARP, Linux `/sys/class/drm` parser, macOS Apple Silicon fallback); SPEC-0012-R61 Implemented; `cargo deny check` and 53 `seeky-infer` provider tests passing.
- 2026-12-05: S1.2 completed — `GpuInfo` extended with optional `device_name`/`driver_version`, `ComponentRole`/`ComponentStatus`/`ComponentRoutingEntry` added, `ProviderBenchmarkReport` extended with optional `model_id`/`gpu_device`/`routing`, and legacy serde tests passing.
- 2026-12-05: Plan approved by maintainer (D1 recorded); S1.1 completed (SPEC-0012 v0.12 R61–R62 and SPEC-0014 v0.19 R103–R104).
- 2026-12-05: Draft plan created in response to maintainer feedback on speed-test summary and Advanced Diagnostics completeness.
