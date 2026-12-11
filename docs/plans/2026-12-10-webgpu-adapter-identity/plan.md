# Identify the physical WebGPU adapter

- **Status:** in progress
- **Owner:** unassigned
- **Approved:** llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029
- **Updated:** 2026-12-10
- **Branch:** plan/2026-12-10-webgpu-adapter-identity
- **Records:** Amend SPEC-0012 R62 and SPEC-0014 R103–R104. A separate ADR and SPEC-0012 R44 amendment are required to ship an adapter preference.

## Current state

- **Next:** S2.1. Verify a supported, runtime-backed physical adapter selection mechanism on the dual-GPU host. Use the pinned-source findings below to rule out reusing any of the displayed inventory indices. Hardware validation is handed off to the maintainer.
- **Work in progress:** None.
- **Verify before continuing:** `cargo test -p seeky-engine --lib component_routing` and, from `apps/desktop`, `node --import ./tests/support/setup.mjs --test tests/unit/settings-routing-diagnostics.test.ts`.
- **Notes for the next agent:** ORT's WebGPU plugin EP device list and the physical Dawn adapter list serve different purposes. The plugin rejects attaching several ORT EP devices, and `adapterIndex` uses Dawn's enumeration.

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

Wave 2 covers evidence for a Windows selector and a subsequent review of
its runtime, settings and calibration contracts. CPU stays the default.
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

### Wave 2 — Physical selection

- [ ] S2.1 Verify a supported adapter identity and selection mechanism on an Intel plus NVIDIA host and record the evidence in this folder.
- [ ] S2.2 Present a concrete adapter preference design for approval, with a superseding runtime decision as needed and an R44 amendment. Specify or split implementation steps, named tests and affected paths before any public contract changes.

**Acceptance** — Demonstrate a round trip on each GPU: a known device is
requested and its actual inference device is independently confirmed.
Demonstrate missing-device, CPU-only and adapter order change cases.
Define startup, fallback, calibration, persisted setting compatibility,
and en/pt UI behavior for the approved design. No picker ships on the
basis of an inventory ordinal alone.

**Tests** — Hardware verification of both adapters, changed adapter order,
and unplug or driver loss. The approved implementation design must name
tests for persisted compatibility, adapter-specific measurement isolation,
typed failed-selection fallback and localization. Report parity (R42),
tested adapter identity, batch-1 query and indexing timings, and memory
cost using Seeky's benchmark tooling.

## Affected files and modules

Wave 1 owns `crates/seeky-engine/src/engine.rs`, the desktop Settings
provider and diagnostics projections and views, the en and pt catalogs,
and `apps/desktop/tests/unit/settings-routing-diagnostics.test.ts`. It
amends SPEC-0012, SPEC-0014 and their index. Propose the shared changelog
and maintainer queue edits for the PR. Wave 2 owns evidence in this plan
folder until the specific mechanism and affected contracts pass review.

## Risks and rollback

A GPU inventory entry can disappear or be reordered. Report the provider
alone when identity cannot be resolved. Reverting Wave 1 restores only
the diagnostic projection. Wave 2 must treat absence and failed parity
the same as accelerator refusal and keep CPU recovery and valid vectors.

## Decisions

- 2026-12-10 — Treat the DXGI enumeration as inventory. Keep the named preference gated on verified physical identity, since neither ORT device order nor a hardcoded Dawn index can identify a named GPU across restarts and device changes.

## Maintainer queue

Verify both adapters on the same Windows host using a runtime-backed
selection method and an independent device identity check. The current
pack's factory does not resolve an ORT hardware device to the Dawn adapter,
and it does not expose Dawn enumeration on Windows. Compare an upstream
adapter identity API with a supported external Dawn context, then record
the option that can verify its identity and keep adapter-specific
calibration. This evidence unlocks the selector design review.

For the Wave 1 desktop check, confirm both detected models appear and that
unresolved WebGPU roles display only the provider, in light and dark and in
en and pt. The existing dual-GPU startup check also verifies that the speed
test no longer names an adapter after a CPU-only run.

## Log

- 2026-12-10 — Codex drafted the plan from source and the dual-GPU startup failure.
- 2026-12-10 — Independent reviewer accepted Wave 1 and the Wave 2 evidence and design scope. The reviewer requested both named and unresolved routing cases and retained compatibility coverage.
- 2026-12-10 — S1.1 implemented and verified; wrote failing engine and mocked IPC regressions first. The Rust and desktop hardware-free suites, formatter, lint, theme, localization and spec checks passed. Handed off S2.1 for physical device validation.
