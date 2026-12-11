# Identify the physical WebGPU adapter

- **Status:** done
- **Owner:** DeepSeek
- **Approved:** llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029
- **Updated:** 2026-12-11
- **Branch:** plan/2026-12-10-webgpu-adapter-identity
- **Records:** ADR-0093, SPEC-0012 R44 and R62–R63, and SPEC-0014 R103–R104 and R124.

## Current state

- **Next:** None. S4.1 is complete under Decision D5's adapter scope: selection/restart, text-component parity, query latency, indexing/RSS and pack/installer sizes are qualified. The quiet-window R6 rerun, host reorder/removal/CPU-fallback and theme/locale checks remain queued maintainer checks; OCR text parity is a separate product/code follow-up. The pack and 0.7.5 are published. No code work in this plan waits on the queued manual checks.
- **Work in progress:** None. The shared changelog and maintainer-queue entries for this plan are proposed in the PR description, not edited on the branch.
- **Verify before continuing:** `cargo test -p seeky-infer --lib webgpu_adapter`, `cargo test -p seeky-infer --features hw-tests --test webgpu_hw -- --nocapture` with the pack assets, and the [qualification evidence](qualification.md).
- **Notes for the next agent:** The Windows picker depends on the LUID-binding pack capability. The stock 0.6.0 pack still supports Automatic. Do not describe this plan's picker as cross-platform; the Linux selector is a separate plan.

## Context and goal

On a Windows host with Intel graphics and an NVIDIA GPU, the ORT WebGPU
factory reported that it accepted only one device. Seeky supplied all
matching ORT devices. It also matched the provider's index to the DXGI
high-performance inventory and identified the first DXGI adapter as the
tested or live GPU. Task Manager numbers independently, and the pinned
plugin's physical selection occurs inside Dawn.

Correct the adapter claims. Give users a named GPU preference once the
engine can verify that the selected physical adapter will serve their
inference workload.

## Scope and compatibility

Wave 1 covers the speed-test summary and Diagnostics' per-role targets and
GPU inventory. Existing Engine and IPC fields keep their types. When
adapter identity is ambiguous the optional physical GPU is absent and the
WebGPU provider remains visible. Index and settings files require no
migration. The single-GPU case can use the sole known hardware candidate.

Waves 2–4 cover a Windows selector and its runtime, settings and
calibration contracts. CPU stays the default.
The opt-in, parity, power and per-workload Auto conditions remain in effect.
No index rebuild or model variant change is needed to switch devices.

## Approach

Keep the OS GPU list as an inventory. In live routing and a measured speed
test, show a hardware name only if one hardware candidate is known or the
runtime confirms its identity. A WebGPU role with ambiguous identity
displays WebGPU without a GPU number. Label inventory numbers as Seeky
ordinals. Mark an adapter selected only from an active reported association.

For selection, find a supported mechanism to resolve a Dawn adapter to a
physical identity and request it using that mapping. The pinned plugin has
an `adapterIndex` option but its Windows module exports the ORT factory
entry points only, and the factory does not pass the selected ORT hardware
device identity to Dawn. The index is process-context specific and can
shift as adapters change. An OS list ordinal or a guessed index would put
the wrong GPU behind a named choice. A provider capability that exposes
the physical identity and accepts a verified selector, or a supported
Dawn context integration, is preferable. Apply a choice at app startup
when the backend requires a process restart. Persist an adapter identifier
only after its stability and privacy have been reviewed. Driver or adapter
changes must invalidate stale calibration. If a selected adapter is gone
or incompatible, surface the existing CPU fallback and preserve search.

Pinned-source evidence:
[plugin factory](https://github.com/microsoft/onnxruntime/blob/plugin-ep-webgpu/v0.6.0/onnxruntime/core/providers/webgpu/ep/factory.cc),
[plugin adapter selection](https://github.com/microsoft/onnxruntime/blob/plugin-ep-webgpu/v0.6.0/onnxruntime/core/providers/webgpu/webgpu_context.cc),
[Windows exports](https://github.com/microsoft/onnxruntime/blob/plugin-ep-webgpu/v0.6.0/onnxruntime/core/providers/webgpu/ep/symbols.def).

## Waves

### Wave 1 — Diagnostics

- [x] S1.1 Amend R62, R103 and R104 and correct GPU labels in engine routing and desktop diagnostics.

**Acceptance** — A CPU-only speed report omits the GPU tested line. On a
two-adapter fixture WebGPU rows have a provider label, the detected names
appear as inventory, and neither GPU is called selected. If the engine
reports a named active GPU, Diagnostics marks only that GPU. Boot and
inference do no additional work. Checking routing uses the existing
inventory only, requiring no new inference latency, memory, or quality
gate.

**Tests** — `component_routing_keeps_physical_gpu_unknown_when_multiple_are_detected`,
`benchmark_report_includes_model_ids_gpu_device_and_routing`,
`advanced_diagnostics_renders_all_four_roles_and_multi_gpu_list`,
`advanced_diagnostics_marks_the_adapter_reported_for_an_active_role`,
`speed_test_does_not_name_a_gpu_for_a_cpu_only_report`,
`speed_test_uses_compact_result_and_opens_provider_details`,
`npm run i18n:check`, and the hardware-free suite. Queue native theme,
locale and multi-GPU confirmation.

### Wave 2 — Physical selection in the existing WebGPU runtime

- [x] S2.1 Add an auditable patch to the pinned native Windows plugin. Advertise the capability in EP device metadata. For explicit selection, bind Dawn's D3D12 request to the selected ORT device LUID and verify the native D3D12 device reports the same LUID before session construction succeeds.
- [x] S2.2 Build a development pack and verify the binding end to end on Intel and NVIDIA. This check requires the maintainer's workstation access under AGENTS §4.5.

**Acceptance** — The default preserves current behavior. A request for a
specific ORT device binds by LUID and cannot fall through to the automatic
adapter. The patch applies to the pinned MIT-licensed plugin source.

**Tests** — `test_adapter_selection_patch_applies_to_pinned_source`
checks the patch against the source before packaging. On the development
pack, `explicit_webgpu_adapter_runs_on_selected_gpu` exercises each physical
adapter and requires a native LUID match. Include invalid LUID,
mismatched context reuse, and Automatic runtime checks in S4.

### Wave 3 — Settings, routing and measurements

- [x] S3.1 Store a private GPU preference and resolve it to the current LUID and ORT device at startup. Scope session and measurement identity to the selected device and driver. Preserve CPU on absence or incompatibility and never accept another WebGPU adapter for a saved explicit choice.
- [x] S3.2 Add a Settings picker using engine-projected named adapter choices and a restart status. Expose a reset to Automatic even if the saved GPU is no longer available. Localize in English and Portuguese.

**Acceptance** — Two selectable GPUs produce an Automatic option and two
names. Picking one is saved across restarts even if DXGI reorders
adapters. After a restart, the picked adapter serves benchmark, embedding,
reranking and OCR roles whenever policy chooses WebGPU. The chosen
adapter gets fresh calibration. Installed v0.6.0 packs and settings
without a GPU key keep their existing Automatic behavior.

**Tests** — `provider_settings_legacy_file_defaults_to_automatic_gpu`,
`gpu_preference_resolves_after_inventory_reorder`,
`unavailable_explicit_gpu_uses_cpu_without_trying_another_adapter`,
`adapter_calibration_does_not_cross_gpu_or_driver`,
`gpu_picker_ipc_and_diagnostics_omit_private_adapter_identity`,
`legacy_webgpu_pack_offers_only_automatic_selection`,
`gpu_picker_lists_detected_names_and_saves_a_pending_choice`,
`gpu_picker_can_reset_a_missing_preference`, and the hardware-free suite.

### Wave 4 — Qualification

- [x] S4.0 Prepare the Windows pack and 0.7.5 candidate with a distinct asset ID, pinned hashes and an upgrade test for a loaded legacy Windows DLL. Build an installer for local testing.
- [x] S4.1 Verify both physical selections and the settings restart flow on the dual-GPU workstation. Record text-component parity, query latency, indexing throughput, memory, pack and installer sizes. R6 is retained from U4 with a quiet-window rerun queued; the host reorder/removal/CPU-fallback is unit-tested and queued as a manual check; OCR text parity is a separate product/code follow-up (Decision D5). The maintainer publishes the qualified pack. Evidence: [qualification](qualification.md), [raw evidence](qualification-evidence.md).

**Candidate acceptance and tests** — The VS 2022 x64 build uses the pinned ORT source and both committed patches. The publisher verifies the hash of every staged file after upload to the asset draft. `test_adapter_selection_patch_applies_to_pinned_source`, `webgpu_pack_notice_names_dawn_dxc` and `webgpu_upgrade_activates_while_windows_holds_the_old_plugin` pass. The 0.7.5 installer embeds the new pack identity and builds with the pinned PDFium resource. The release performance and native Settings gates are scoped by D5 and queued where noted.

**Acceptance and tests under D5** — The same Intel/NVIDIA host switches
both directions with independent device confirmation and the restart flow;
reorder or loss preserves identity or uses CPU (unit-tested; the physical
removal check is queued). The selected-adapter speed test and the text
components' parity are recorded, with batch-1 query p50/p95, indexing
throughput, peak RSS and VRAM, pack and installer sizes. R46/S5/VRAM and
R6 are retained from the committed U4 gate for the unchanged automatic
path; a quiet-window R6 rerun is queued. OCR text parity is a separate
product follow-up and is not claimed by this plan. Verify Intel selection
correctness and the package validation/settings upgrade on an existing
installation; the theme x locale visual check is queued.

## Affected files and modules

Wave 1 owns `crates/seeky-engine/src/engine.rs`, the desktop Settings
provider and diagnostics projections and views, the en and pt catalogs,
and `apps/desktop/tests/unit/settings-routing-diagnostics.test.ts`.
Waves 2-4 also own the WebGPU pack recipe and tests in
`tools/model-export/`, `crates/seeky-infer/src/{webgpu.rs,provider,session.rs,benchmark.rs,runtime.rs}`,
provider settings and routing in `crates/seeky-engine/`, the provider
contracts in `crates/seeky-core/`, the optional pack in
`crates/seeky-provision/`, provider settings and IPC in `apps/desktop/`,
the release metadata and version bump (`Cargo.toml`, `Cargo.lock`,
`apps/desktop/package{,-lock}.json`, `README.md`, `docs/user/`), the
golden fixtures and release-surface tests, and this plan's validation
report. SPEC-0012, SPEC-0014 and their index follow the accepted behavior.
`CHANGELOG.md` and the maintainer queue are shared files; their proposed
entries are in the PR description for the maintainer to apply on merge.

## Risks and rollback

A GPU inventory entry can disappear or be reordered. Report the provider
alone when identity cannot be resolved. Reverting Wave 1 restores only
the diagnostic projection. Wave 2 must treat absence and failed parity
the same as accelerator refusal and keep CPU recovery and valid vectors.

## Decisions

- 2026-12-10 — Treat the DXGI enumeration as inventory. Keep the named preference gated on verified physical identity, since neither ORT device order nor a hardcoded Dawn index can identify a named GPU across restarts and device changes.
- 2026-12-10 — Proposed ADR-0093. Reuse Dawn's existing D3D12 LUID constraint inside the plugin so the confirmed native device represents the user's saved physical choice.
- 2026-12-10 — Separate candidate assembly (S4.0) from release qualification (S4.1), so a local Windows installer can be tested while the release checks run. ADR-0042 governs asset trust: the release compiles in the manifest and pins file hashes. ADR-0093's reference to a signed manifest does not add a signing mechanism.
- 2026-12-10 - Native Settings testing exposed a false Intel label during the speed test. `ort::SessionBuilder::with_devices` strips the public EP-name prefix and ONNX Runtime stores the option under `ep.webgpuexecutionprovider.*`. The plugin read the public name, so it skipped native LUID verification. Match the stored key, reject the earlier capability revision, and invalidate adapter-specific measurements recorded by that candidate. Verify the actual device using per-process Windows GPU Engine counters in addition to verifying native session creation.
- 2026-12-11 - Retain the committed [U4 gate report](../../benchmarks/results/2026-12-01-u4-webgpu-gate/report.md) for R46/S5/R6/VRAM: R46 1.6455x (95% CI 1.5397-1.7071; ADR-0057 floor 1.5), S5 1.21 (1.20-1.23), R6 2.63 s, 0.92 GB peak RSS and 3,770 MiB peak VRAM. The `0.6.0-seeky.2` delta is the LUID request/verification plus the capability revision and adds no inference, model, precision or calibration work when no explicit choice is saved; the new pack's selection, text-component parity, exploratory T2 indexing/RSS (1.598x), search p95 (32.07 ms) and pack/installer sizes are recorded in [qualification](qualification.md) and [evidence](qualification-evidence.md). The new-pack startup runs (4.8-6.6 s semantic-capable) are invalid as an R6 gate because the quiet window was not verified and the OS cache was uncontrolled; a quiet-window rerun is queued. This is the S4.1 evidence mapping the acceptance review requested.
- 2026-12-11 - Decision D5: scope S4.1 to the adapter feature. Text-component parity (embedder/reranker), both physical selections and the restart flow, query latency, T2 indexing/RSS, and pack/installer sizes are qualified. OCR text parity is not implemented by the current OCR loader (`runtime.rs` records the load and hash verification only) and is a separate product follow-up; only load/probe metrics are claimed for OCR. R6 is retained from U4 for the unchanged automatic path with a quiet-window rerun queued; the host reorder/removal/CPU-fallback and theme x locale visual checks are queued manual checks. Publication remains maintainer-queued. This is the maintainer-directed completion scope; a full gate rerun remains available before release.

## Maintainer queue

The adapter feature is qualified under Decision D5. The queued maintainer
checks are the quiet-window R6 rerun on `0.6.0-seeky.2`, the host
reorder/removal/CPU-fallback check, and the theme x locale visual check.
OCR text parity is a separate product/code follow-up, not a manual check.
The pack and 0.7.5 installer are published (`v0.7.5` and
`assets-stable-2026.12.11.1`). The remaining checks are proposed in the PR
description and listed in [`../maintainer-queue.md`](../maintainer-queue.md);
no code work in this plan waits on the manual checks.

For the Wave 1 desktop check, confirm both detected models appear and that
unresolved WebGPU roles display only the provider, in light and dark and in
en and pt. The existing dual-GPU startup check also verifies that the speed
test no longer names an adapter after a CPU-only run.

## Log

- 2026-12-10 — Codex drafted the plan from source and the dual-GPU startup failure.
- 2026-12-10 — Independent reviewer accepted Wave 1 and the Wave 2 evidence and design scope. The reviewer requested both named and unresolved routing cases and retained compatibility coverage.
- 2026-12-10 — S1.1 implemented and verified; wrote failing engine and mocked IPC regressions first. The Rust and desktop hardware-free suites, formatter, lint, theme, localization and spec checks passed. Handed off S2.1 for physical device validation.
- 2026-12-10 — `llm:gpt-6@revision-unavailable` accepted S2.1 for development under ADR-0029. The review requires separate acceptance of ADR-0093 and the exact engine, IPC, settings and desktop contracts before S3.
- 2026-12-10 — S2.1 patch validated against the pinned ONNX Runtime checkout. The same reviewer accepted ADR-0093 and the [selector contracts](selector-contracts.md) for S3. The maintainer authorized development-pack GPU checks on both adapters.
- 2026-12-10 — S2.2, S3.1 and S3.2 complete. The Windows picker, opaque token, startup choice and adapter-specific calibration are implemented. [Hardware checks](development-validation.md) confirmed embeddings on both selected GPUs. S4.1 retains production pack and native Settings restart verification.
- 2026-12-10 — The maintainer reproduced unexpected RTX 3090 activity with Intel selected in the local candidate. The option-prefix regression test failed on the candidate patch. Earlier tests verified the name and successful inference, so their physical-device conclusions are withdrawn.
- 2026-12-10 - Rebuilt the corrected Windows pack and 0.7.5 installer. The clean-source patch check and the Windows legacy DLL upgrade test passed. The publisher verified all 35 files in the new draft, and both speed-test runs passed with independent GPU activity recorded in [development validation](development-validation.md).
- 2026-12-11 - The maintainer handed the plan off from Codex and directed the cross-platform follow-up. DeepSeek resumed at S4.0 and committed the corrected 0.7.5 candidate, capability revision 2 and pack manifest; S4.1 was next.
- 2026-12-11 - S4.1 qualified the Windows pack on the Intel + RTX 3090 host. Both native selections and the restart flow were confirmed by adapter-scoped speed-test records; the six-test hardware suite passed with the explicit-adapter test skipped, and the two separate one-test runs are the explicit evidence. Text-component parity passed; the OCR role is load/probe only and OCR text parity is a separate product/code follow-up. The candidate pack is 42,703,550 bytes; the installer download is 11,265,148 bytes and the installed app directory is 41,069,325 bytes; the exploratory T2 indexing run measured 1.598x WebGPU/CPU throughput and the search run p95 32.07 ms. Evidence: [qualification](qualification.md). R6 quiet-window rerun, host reorder/removal/CPU fallback, the theme x locale visual check and publication remain maintainer-queued (Decision D5).
- 2026-12-11 - Acceptance-review findings addressed: added the [raw evidence appendix](qualification-evidence.md), corrected the embedder/reranker parity attribution and the skipped explicit-test note, clarified that OCR is load/probe only and not text-parity, recorded the retained U4 gate in Decisions, added the search p95 and the rollback/upgrade note, corrected the 0.7.5 release-candidate status in README/user docs, moved CHANGELOG and maintainer-queue edits to the PR description, and added the capability-revision regression test. The 60 s fixture deadline in 57b8171a protects slow CI runners; the governed shutdown budget is unchanged.
- 2026-12-11 - Published. PRs #216-#218 merged into `main`; tag `v0.7.5` points at `a0c00103` and the Release workflow published [Seeky 0.7.5](https://github.com/bgeneto/seeky/releases/tag/v0.7.5) with the Windows NSIS/MSI, Linux AppImage/deb/rpm and `SHA256SUMS.txt` (NSIS 11,154,224 bytes; MSI 15,581,184; deb 16,166,292; rpm 16,172,047; AppImage 93,755,896). The pinned pack and model assets are public at [assets-stable-2026.12.11.1](https://github.com/bgeneto/seeky/releases/tag/assets-stable-2026.12.11.1) (36 unique content-addressed files, 46 manifest entries).
