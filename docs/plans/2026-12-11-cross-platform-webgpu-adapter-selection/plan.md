# Select the physical WebGPU adapter on Windows and Linux

- **Status:** done
- **Owner:** DeepSeek
- **Approved:** maintainer direction, 2026-12-11, ADR-0029
- **Updated:** 2026-12-11
- **Branch:** plan/2026-12-11-cross-platform-webgpu-adapter-selection
- **Records:** ADR-0094 (supersedes ADR-0093), SPEC-0012 R44 and R62-R63, SPEC-0014 R124, SPEC-0013 R39-R41

## Current state

- **Next:** None. PRs #216-#218 merged into `main` and `v0.7.5` is published with the pinned assets. The Intel + NVIDIA Linux host check remains maintainer-queued.
- **Work in progress:** None. The final squash and main landing are complete.
- **Verify before continuing:** `cargo test -p seeky-infer --lib webgpu`, `cargo test -p seeky-engine --lib gpu`, `cargo test -p seeky-provision`, the two Python pack suites, and `python tools/spec-tests/spec_tests.py --check`; see [`qualification.md`](qualification.md).
- **Notes for the next agent:** The Windows pack (0.6.0-seeky.2, capability `SeekyD3D12AdapterLuid=2`) is qualified and must not be rebuilt for this plan. The Linux pack is a separate recipe and artifact. The desktop contract is unchanged; do not fork it per platform. The packs are published at `assets-stable-2026.12.11.1`.

## Context and goal

The Windows plan `2026-12-10-webgpu-adapter-identity` shipped a verified
physical GPU picker, but its choices come from DXGI and its binding from a
native D3D12 LUID capability in an optional pack. On Linux the engine's
`crates/seeky-infer/src/webgpu_adapter.rs` still returns
`Vec::new()` outside Windows, while Seeky ships a Linux WebGPU pack. On a
Linux laptop with an Intel/AMD iGPU and a discrete GPU, the picker is absent
and WebGPU work can stay on the integrated adapter. The Settings contract
(`GpuDevicePreferences`, opaque tokens, restart notice, active name) is
already platform-neutral; the engine and the pack are the gap.

Dawn already supports both identities: the D3D12 LUID request and the
Vulkan `RequestAdapterOptionsVulkanUUIDs` request with
`AdapterPropertiesVulkanUUIDs` verification. ORT's Linux discovery exposes
only `pci_bus_id`, and the stock plugin exposes `adapterIndex`; neither is a
safe stable identity. The outcome: the same named-device picker, driven by
the runtime's own adapter list, on Windows and Linux, with Windows keeping
its existing verified LUID path.

## Scope and non-scope

- In scope: a versioned runtime enumeration export in the optional WebGPU
  pack; a Vulkan UUID binding and verification; Linux engine selection,
  persistence, resolution and fallback; the Linux pack recipe/artifact and
  manifest; unit, mocked-UI and hardware tests; ADR-0094, SPEC-0012 R44 and
  R62-R63, SPEC-0014 R124, SPEC-0013 pack tests; docs and the changelog
  entry (proposed in the PR because it is a shared file).
- Not in scope: changing the desktop contract, the Settings layout, the
  picker's strings, or the Windows pack artifact; macOS arm64 selection;
  the ORT upstreaming work (Phase 3, after both platforms are stable);
  Linux performance/quality gates beyond selector correctness; publishing
  the release (maintainer action).

## Approach and rejected alternatives

ADR-0094 records the decision. In short:

1. The adapter-aware pack enumerates the runtime's Dawn adapters through a
   versioned `extern "C"` export (`SeekyWebGpuEnumerateAdaptersV1`). Each
   entry has a public name, vendor/device IDs, discrete class, driver
   description, and a private identity: LUID on Windows, `deviceUUID` +
   `driverUUID` on Linux. The engine copies the public fields and keeps the
   identity private.
2. Windows keeps ADR-0093: DXGI/PnP choices, LUID binding, native LUID
   verification. Linux uses the runtime list: save a hash of
   `deviceUUID`, re-enumerate at startup, refresh `driverUUID`, and pass
   both UUIDs in the provider option. The pack chains
   `RequestAdapterOptionsVulkanUUIDs` and verifies the created adapter.
3. A missing export means a stock pack and Automatic. A missing, zero-UUID,
   ambiguous or failed choice is a typed refusal and CPU fallback; the
   saved token stays visible for reset.
4. The Linux pack is built from the same pinned ORT source and recipe rules
   with a separate platform patch and a distinct asset ID. The Windows
   artifact is untouched, preserving its provenance.

Alternatives rejected: keep Windows-only; OS env vars; a second engine-side
Vulkan stack; persisted `adapterIndex`; external Dawn instance; helper
process isolation. Reasons are in ADR-0094.

## Waves

### Wave 1 - Contract

- [x] S1.1 Write this plan and ADR-0094; mark ADR-0093 superseded; update the ADR index.
- [x] S1.2 Amend SPEC-0012 R44/R62-R63 and SPEC-0014 R124, their changelogs/index, and name the new tests. Land the amendments with the first green engine tests (S3.1/S3.2) so the spec-tests check never names a missing test. - DeepSeek, 2026-12-11

**Acceptance:** the ADR/plan and spec text describe one contract for two
platform bindings; no document calls the Windows-only picker cross-platform;
the plan and spec checks pass; the reviewer accepts the contract.

**Tests:** `python tools/spec-tests/spec_tests.py --check`,
`python tools/plan-status/plan_status.py --check`, and the ADR index check.

### Wave 2 - Linux pack and runtime binding

- [x] S2.1 Add `tools/model-export/recipes/webgpu-ep-linux-x64/` with the platform patch, pack manifest, notice and build instructions. The patch adds `SeekyWebGpuEnumerateAdaptersV1`, the `seekyAdapterUuid`/`seekyAdapterDriverUuid` options, the Vulkan request chain and the `AdapterPropertiesVulkanUUIDs` verification. The stock/Automatic path and the Windows code stay unchanged. - DeepSeek, 2026-12-11
- [x] S2.2 Build the Linux `.so` in WSL2 from the pinned ORT commit, stage it, and verify the export lists the runtime adapters and the ABI version. Record the build command, hashes, sizes and any limitations. - DeepSeek, 2026-12-11

**Acceptance:** the patch applies cleanly to the pinned source; the export
returns a stable, versioned list; the Vulkan UUID request and verification
compile; a zero or missing UUID is rejected; the stock path is unchanged.

**Tests:** `test_linux_adapter_patch_applies_to_pinned_source`,
`test_linux_adapter_patch_names_the_runtime_identity`,
`test_webgpu_adapter_export_abi_is_versioned`,
`test_linux_adapter_export_source_matches_the_frozen_abi`,
`test_linux_adapter_export_returns_the_runtime_adapters` (an env-gated
ctypes harness against the built pack), plus
`linux_adapter_choices_use_the_runtime_export_identity`,
`linux_zero_uuid_adapter_is_not_selectable`,
`linux_zero_driver_uuid_adapter_is_not_selectable` and
`linux_duplicate_device_uuid_is_not_selectable` in the engine.

### Wave 3 - Engine selection

- [x] S3.1 Generalize `WebGpuAdapterChoice`/`WebGpuSelection` to an
  `AdapterBinding` (Windows LUID or Vulkan device/driver UUID), add the
  Linux runtime enumeration and key derivation, and keep the existing
  Windows behavior. Tests first. - DeepSeek, 2026-12-11
- [x] S3.2 Pass the Vulkan UUIDs to the provider on Linux, attach one
  WebGPU EP device, and keep the Windows LUID path. Add `libloading` (ISC,
  already in the lock) and a pure binding-options helper. Tests first. - DeepSeek, 2026-12-11
- [x] S3.3 Land the spec amendments and the mocked-IPC/UI Linux picker
  test; extend the privacy test; document the engine behavior. - DeepSeek, 2026-12-11

**Acceptance:** on Linux the picker lists the runtime's Vulkan names,
saves a pending choice, resolves it after restart, and shows the confirmed
device; a driver change keeps the saved device and resets calibration; a
zero/missing/duplicate UUID is not selectable and a saved one becomes
`Unavailable` with CPU fallback; the pack verifies the created Dawn adapter
before inference while ORT's EP device is only the attach slot; no private
identity crosses IPC or logs; the Windows tests and picker are unchanged.

**Tests:**
`linux_adapter_choices_use_the_runtime_export_identity`,
`linux_adapter_key_ignores_driver_uuid_changes`,
`linux_zero_uuid_adapter_is_not_selectable`,
`linux_zero_driver_uuid_adapter_is_not_selectable`,
`linux_duplicate_device_uuid_is_not_selectable`,
`linux_software_adapter_is_not_selectable`,
`linux_adapter_binding_requires_device_and_driver_uuid`,
`explicit_adapter_passes_platform_binding_options`,
`gpu_picker_ipc_and_diagnostics_omit_private_adapter_identity`,
`linux_gpu_picker_lists_vulkan_names_and_saves_a_pending_choice`,
`advanced_diagnostics_does_not_match_independent_linux_inventory_and_vulkan_lists`,
`gpu_preference_resolves_after_inventory_reorder`,
`unavailable_explicit_gpu_uses_cpu_without_trying_another_adapter`,
`adapter_calibration_does_not_cross_gpu_or_driver`.

### Wave 4 - Pack, qualification and release

- [x] S4.1 Add the Linux pack asset to `crates/seeky-provision/manifests/stable.json` with the staged hash, license and notices; update the committed-manifest and pack-surface tests. The existing `legacy_webgpu_pack_offers_only_automatic_selection` UI test stays green; the engine returns no choices when the export is absent. - DeepSeek, 2026-12-11
- [x] S4.2 Qualify on the available WSL2/Debian Vulkan stack: verify the export, the software filtering and the unit-tested zero-UUID/zero-driver/duplicate refusals. No zero-UUID runtime adapter was available, so that refusal row is unit-tested only. Run the Windows picker/hardware regression. Record the evidence and the Intel+NVIDIA Linux host gate. - DeepSeek, 2026-12-11
- [x] S4.3 Update the user docs (Linux picker, Windows unchanged) and propose the changelog entry; add the Linux dual-GPU manual check and publication to the maintainer queue (both shared files are proposed in the PR description, not edited on this branch). - DeepSeek, 2026-12-11
- [x] S4.4 Run the full green suite, the subagent review, address findings, and open the PR. - DeepSeek, 2026-12-11

**Acceptance:** the committed Linux pack asset is verifiable and the
manifest test passes; the WSL evidence shows the export and the software
filtering, the zero/duplicate UUID refusals are unit-tested; Windows remains
green; the docs describe the picker as available on both platforms where the
pack supports it; the Linux dual-GPU host check is the only remaining
qualification gate.

## Affected files and modules

- `tools/model-export/recipes/webgpu-ep-linux-x64/` (new): patch,
  `pack.json` (stock wheel), adapter-selection notice, build notes;
  `tools/model-export/tests/test_linux_adapter_patch.py` and
  `test_stage_pack.py`.
- `tools/model-export/src/seeky_model_export/stage_pack.py`: the narrow
  `MANUAL_ASSETS` allowlist for source-built packs (D-0156).
- `crates/seeky-infer/src/webgpu_adapter.rs`,
  `crates/seeky-infer/src/webgpu_adapter/linux_adapters.rs` (new),
  `crates/seeky-infer/src/webgpu.rs`, `session.rs`, `runtime.rs`,
  `crates/seeky-infer/Cargo.toml`, `Cargo.toml` (`libloading`).
- `crates/seeky-provision/manifests/stable.json`,
  `crates/seeky-provision/tests/{committed_manifest,webgpu_pack_surface}.rs`,
  `crates/seeky-provision/src/provision/tests.rs` if the pack list changes.
- `crates/seeky-engine/src/engine.rs` (the picker projection's optional
  `inventory_index`; Windows keeps the inventory slot, Linux omits it; no
  command or schema change).
- `crates/seeky-engine/tests/reconcile.rs`: a test-only `allow(dead_code)` for
  the Windows-only cache-reuse fixture so Linux clippy stays warning-free.
- `apps/desktop/tests/unit/settings-routing-diagnostics.test.ts` (mocked
  Linux choices and the cross-source diagnostics rule);
  `apps/desktop/src/settings/diagnostics.ts` (name + index match only).
- `docs/adr/0094-cross-platform-webgpu-adapter-selection.md`,
  `docs/adr/README.md`, `docs/specs/SPEC-0012-*.md`,
  `docs/specs/SPEC-0014-*.md`, spec indexes,
  `docs/plans/2026-12-11-cross-platform-webgpu-adapter-selection/`,
  `docs/user/*`. The `CHANGELOG.md` and maintainer-queue entries are
  proposed in the PR description instead of edited on the branch.

Public contracts: the `GpuDevicePreferences` shape, the Settings token
semantics and the existing `providers.webgpu_adapter` key stay compatible.
The provider option names and the pack export are internal to the
engine/pack; the manifest gains a Linux asset.

## Risks and rollback

- **Linux build/qualification:** the WSL2 Vulkan stack may expose only a
  software adapter with a zero UUID. The selector logic is unit-tested; the
  Intel+NVIDIA Linux host check is queued. Rollback: keep the Linux pack
  unlisted and the picker absent (stock Automatic) until the host check
  passes.
- **Driver UUID changes:** the saved key ignores the driver UUID and the
  binding refreshes it; the calibration is scoped to the driver. A missing
  device UUID is never guessed.
- **Pack ABI:** the export is versioned and optional; a mismatched version
  yields no choices, not a crash. The C struct layout is fixed-size and
  documented for both sides.
- **Windows regression:** the Windows pack and code path are untouched;
  the existing qualification and tests remain the reference.
- **Publication:** the manifest points to a staged/hashed Linux asset; the
  public release and pack upload are maintainer actions (AGENTS §4.5).
- **Rollback:** revert the plan branch; the stock pack and Automatic path
  remain compatible because the picker is capability-gated.

## Open questions

| # | Question | Options | Recommendation | Blocks |
|---|---|---|---|---|
| 1 | Does WSL2 expose a nonzero Vulkan UUID for lavapipe? | nonzero: run an explicit selection; zero: record the refusal and rely on the Linux host gate | record both paths in S4.2 | S4.2 evidence, not the implementation |
| 2 | Which upstream option name should ORT adopt? | `adapterLuid`/`adapterUuid`; a generic identity struct | propose both in Phase 3 | nothing in this plan |

## Decisions

### D1 - Keep the Windows and Linux pack patches separate (2026-12-11)

- By: DeepSeek
- Options: extend the Windows patch into a cross-platform patch; add a
  Linux-only patch beside it.
- Chosen: the Linux-only patch, because the qualified Windows pack's source
  provenance must stay reproducible and unchanged; the shared header changes
  are no-ops on Windows.
- Revert: merge the patches after both packs are rebuilt and re-qualified.

### D2 - Persist the Vulkan device UUID, refresh the driver UUID (2026-12-11)

- By: DeepSeek
- Options: hash the UUID pair; hash the device UUID only.
- Chosen: device UUID only, because it survives driver updates while the
  calibration scope still follows the refreshed driver UUID.
- Revert: change the key derivation and reset saved Linux choices.

### D3 - The runtime export is optional and capability-gated (2026-12-11)

- By: DeepSeek
- Options: require the export on every pack; treat it as optional.
- Chosen: optional, because the stock pack must keep working in Automatic
  and a missing symbol must only hide the picker.
- Revert: none needed; the stock path is the baseline.

### D4 - The Vulkan UUID binding is authoritative; the ORT EP device is an attach slot (2026-12-11)

- By: DeepSeek, required by the S4.4 review.
- Options: add PCI identity to the pack ABI and match ORT's EP device; record
  that the provider-level UUID verification is the binding and the ORT EP
  device is not assumed to equal the runtime list entry.
- Chosen: the provider-level binding, because Dawn exposes no PCI bus id in
  its adapter properties, ORT's Linux discovery exposes `pci_bus_id` but no
  Dawn UUID, and the runtime list order is independent. The pack refuses a
  session whose created `AdapterPropertiesVulkanUUIDs` do not match the saved
  device and driver; the confirmed name comes from the runtime list, not the
  ORT device metadata. The Linux host gate must confirm both.
- Revert: extend the pack export with a stable PCI/Vulkan identity and match
  the ORT device once Dawn/ORT expose one.

### D5 - The V1 adapter ABI is frozen and fail-closed (2026-12-11)

- By: DeepSeek, required by the S4.4 review.
- Options: negotiate an entry size at runtime; freeze V1 with compile-time
  layout assertions and require a new symbol for any change.
- Chosen: freeze V1, because both sides now assert size 376 and fixed offsets
  in C and Rust; a newer pack with a different layout must export
  `SeekyWebGpuEnumerateAdaptersV2`. A zero driver UUID and duplicate device
  UUID are refused; the engine never chooses an ambiguous adapter.
- Revert: add a versioned size handshake before accepting a layout change.

### D6 - Source-built packs use the narrow D-0156 manual-staging path (2026-12-11)

- By: DeepSeek, required by the S4.4 review.
- Options: invent a pinned draft-URL recipe for the built `.so`; add a
  documented manual allowlist in `stage_pack`.
- Chosen: the manual allowlist, because the pack bytes are built from the
  pinned ORT source and committed patch, not a wheel or URL; the allowlist
  names each asset and its build notes, and the stock `pack.json` still
  stages the upstream wheel. The `publish-assets` runner therefore refuses
  these assets with instructions; publication stays a maintainer action.
- Revert: add a supported draft-URL source and remove the allowlist entries.

## Log

- 2026-12-11 - DeepSeek - plan drafted after the Windows plan's S4.1
  qualification; ADR-0094 proposal and Linux runtime binding design.
- 2026-12-11 - DeepSeek - plan and ADR-0094 approved by maintainer
  direction; ADR-0093 marked superseded. Next: S2.1 pack patch/recipe.
- 2026-12-11 - DeepSeek - `wip`: the Linux patch applies to the pinned
  source, the engine adapter abstraction and Linux tests are green on
  Windows and in WSL, the spec amendments and Linux UI test are in, and the
  ORT Linux build is running. The pack is not staged yet; S2.2/S3.3/S4
  remain.
- 2026-12-11 - DeepSeek - S2.1/S2.2 complete: the Linux `.so` built in
  WSL2, the export probe returned lavapipe with a nonzero UUID but
  `is_software=1` (correctly filtered), and the pack staged with the
  manifest/test update in progress. S3.1-S3.3 complete: the engine tests,
  spec amendments and Linux UI test are green. Evidence:
  [qualification](qualification.md). The Intel + NVIDIA Linux host and the
  publication remain queued; S4.2 Windows regression, S4.3 queue/changelog
  and S4.4 review/PR remain.
- 2026-12-11 - DeepSeek - S4.1-S4.3 complete: manifest
  `stable-2026.12.11.1` with the Linux `0.6.0-seeky.1-linux-x64` asset,
  the Linux notice, manifest/pack-surface tests and user docs; the
  qualification records the staged `.so` and the lavapipe export probe.
  The full Windows/Linux workspace suites are running for S4.4. The
  Intel + NVIDIA Linux host and publication are queued.
- 2026-12-11 - DeepSeek - S4.4 review fixes: V1 ABI frozen with C/Rust
  static assertions; zero driver UUID and duplicate device UUID refused;
  calibration scoped to the Vulkan driver UUID; the ORT EP device is the
  attach slot (D4); Linux omits the Windows inventory index and diagnostics
  require name and index; stock and adapter notices split; source-built
  packs on the narrow D-0156 manual path (D6); real ctypes export harness;
  Linux-only `dead_code` lint fix in `reconcile.rs`. The `.so` rebuilt to the
  same hash. Re-review and full suites remain.
- 2026-12-11 - DeepSeek - S4.4 re-review accepted the code/test gate; R1
  (R44 platform wording) and the final plan evidence were the remaining
  actions. Final green evidence: `phase2-final-win.log` (`ALL GREEN`),
  `phase2-final-linux.log` (143 test binaries, clippy exit 0),
  `phase2-final-frontend.log` (614 tests), `phase2-win-hw-all.log` (6 passed)
  plus the RTX 3090 and Intel selections. Linux `.so` SHA-256 `b07f4f96…`,
  notice `739a41ae…`, pack 21,280,700 bytes; the Python recipe and staging
  suites pass 5 + 21. Squash and stacked PR remain.
- 2026-12-11 - DeepSeek - S4.4 complete. Squashed to one green commit and
  opened stacked PR #217 (`plan/2026-12-11-cross-platform-webgpu-adapter-selection`
  on `plan/2026-12-10-webgpu-adapter-identity`); retarget to `main` after
  #216 merges. R44 platform wording and the final plan/qualification evidence
  are in. The Linux Intel + NVIDIA host check and publication are
  maintainer-queued.
- 2026-12-11 - DeepSeek - Final rerun after the last serialization test:
  `phase2-final2-win.log` ends `ALL GREEN`; `phase2-final2-linux.log` has
  143 test binaries and clippy exit 0. No regressions.
- 2026-12-11 - DeepSeek - Published. #216-#218 merged into `main`; the
  Release workflow published [Seeky
  0.7.5](https://github.com/bgeneto/seeky/releases/tag/v0.7.5) and the
  pinned [assets
  `stable-2026.12.11.1`](https://github.com/bgeneto/seeky/releases/tag/assets-stable-2026.12.11.1)
  (36 unique files). The Linux Intel + NVIDIA host check remains queued.

