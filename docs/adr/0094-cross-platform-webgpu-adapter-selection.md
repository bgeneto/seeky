# ADR-0094 - Select the physical WebGPU adapter on Windows and Linux

- **Status:** Accepted (maintainer direction, 2026-12-11, ADR-0029)
- **Date:** 2026-12-11
- **Related:** supersedes [ADR-0093](0093-windows-webgpu-adapter-selection.md); ADR-0022, ADR-0042, ADR-0053, ADR-0056, ADR-0057, ADR-0073; SPEC-0012 R44 and R62-R63, SPEC-0014 R124, SPEC-0013 R39-R41

## Context

ADR-0093 delivered a named, verified physical GPU choice on Windows: the
optional adapter-aware WebGPU pack advertises a capability, binds the
selected ORT device's LUID through Dawn's D3D12 request, and verifies the
native device. The persistent identity is a hash of the Windows PnP
hardware key; a saved choice applies at the next process start.

The same product need exists on Linux. Seeky ships the WebGPU pack for
Linux x86_64 (ADR-0053) and Linux laptops commonly expose an Intel or AMD
integrated GPU next to a discrete one. Yet the engine's
`webgpu_adapter::choices` returns an empty list outside Windows, so the
Settings picker never appears and users cannot move WebGPU work to the
discrete GPU. The feature is currently described, tested and patched as a
Windows capability, which is the wrong shape for a cross-platform product.

The desktop contract is already platform-neutral: `GpuDevicePreferences`
carries names, opaque temporary tokens, a saved token, an unavailable
flag, a restart flag and the active device name; the engine privately maps
tokens to a persisted preference. The gap is in the engine and the pack,
not in the UI.

The pinned Dawn already supports both platform identities. The D3D12
backend accepts a LUID-constrained request. The Vulkan backend accepts
`RequestAdapterOptionsVulkanUUIDs` (`deviceUUID` plus `driverUUID`) and
reports `AdapterPropertiesVulkanUUIDs`; `BackendVk.cpp` filters physical
devices by both UUIDs. ORT's Linux device discovery exposes a `pci_bus_id`
but no Dawn UUID, and the pinned ORT plugin offers only `adapterIndex`
besides the Seeky LUID patch. Reusing an OS inventory ordinal is unsafe
because Dawn may skip adapters and enumeration order is process-relative.

## Decision

- **The adapter-aware pack owns the selectable list and the identity.**
  On Linux a versioned, optional C ABI export from the pack enumerates the
  adapters the runtime will use: public name, vendor/device IDs, discrete
  class, driver description, and the private identity (Vulkan `deviceUUID`
  plus `driverUUID`). Windows keeps ADR-0093's capability and DXGI/PnP
  path; it does not add the Linux export. A stock pack yields no named
  choices and keeps Automatic. The engine never invents an OS ordinal or a
  model name.
- **One desktop contract, two platform bindings.** The Settings picker,
  opaque tokens, restart notice, saved-token reset and active-device line
  are unchanged. Windows keeps ADR-0093's verified LUID binding and
  PnP-key persistence. Linux binds the saved choice with
  `RequestAdapterOptionsVulkanUUIDs` and verifies the returned adapter's
  `AdapterPropertiesVulkanUUIDs` before inference. macOS arm64 has one GPU
  and no picker.
- **On Linux the provider-level UUID is the authoritative binding.** ORT's
  own Linux GPU discovery creates the EP device that anchors the session,
  but it exposes `pci_bus_id`, not the Dawn UUID, and the runtime list order
  is independent of the OS list. The engine therefore does not claim that
  the ORT EP device is the selected adapter; the pack refuses a session
  whose created Dawn adapter does not match the saved `deviceUUID` and
  `driverUUID`. The active device name reported to the desktop comes from
  the verified runtime choice, and the Linux host gate must confirm both
  the bound UUID and the reported name.
- **Persistence is a private hash of a stable hardware key.** Windows uses
  the PnP hardware key (the LUID is per boot); Linux uses the Vulkan
  `deviceUUID` (stable across restarts). The `driverUUID` is refreshed from
  the current enumeration at each start and is not part of the saved key.
  The existing `providers.webgpu_adapter` setting and legacy Automatic
  behavior remain compatible; no schema migration is required.
- **Apply at the next process start, fail closed, never silently switch.**
  The engine resolves the saved key against the current runtime list before
  any WebGPU calibration or session. A missing, zero-UUID, ambiguous,
  unsupported or failed explicit choice reports a typed refusal, keeps the
  choice visible for reset, and uses CPU. It never falls through to another
  physical GPU. Calibration and measurements are scoped to the resolved
  device and driver; switching does not change the embedding space or
  rebuild an index.
- **The adapter list is a runtime capability, not an OS inventory.** The
  picker appears only when the installed pack advertises the capability and
  returns at least two selectable named adapters. The desktop never learns
  the LUID, UUIDs, PnP key, or driver UUID; logs and IPC omit them.
- **The Linux pack is built from the same pinned ORT source and recipe
  rules as Windows**, with a platform patch and the MIT/third-party notices
  required by ADR-0022 and ADR-0042. It uses a distinct asset identifier and
  pinned hashes; stock packs remain usable in Automatic. Publication is a
  maintainer release action.
- **Upstream the selector when stable.** The preferred long-term owner is
  the ONNX Runtime WebGPU provider (`adapterLuid`/`adapterUuid` or a generic
  identity option). The Seeky fork is temporary; dropping it is follow-up
  work, not part of this decision.

## Consequences

- Forbidden: selecting by persisted `adapterIndex` or an OS inventory
  ordinal; silently binding a different adapter; exposing raw LUID/UUID/PnP
  identity in settings, logs, diagnostics, copied logs, or IPC; making a
  GPU or a named selection required for search; comparing scores across
  devices.
- The picker becomes visible on Linux exactly where the pack can enumerate
  and select, with Vulkan names; the Windows path and the stock-pack
  Automatic path are unchanged.
- The engine gains a small platform adapter layer and a direct
  `libloading` dependency to call the pack export; the pack gains a small
  Vulkan binding and a versioned enumeration ABI. The Linux pack must be
  published before the release that embeds a manifest pointing to it.
- The Linux dual-GPU (Intel + NVIDIA) manual check and a Windows regression
  check remain qualification gates; they do not block development on the
  WSL/software Vulkan path.
- Upstreaming later removes the fork but not the desktop contract.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Keep the picker Windows-only | Inconsistent product; Linux dual-GPU users install the pack and cannot fix the wrong adapter. The desktop contract and the pack are already platform-neutral. |
| Select with OS environment variables (`DRI_PRIME`, `MESA_VK_DEVICE_SELECT`, `VK_ICD_FILENAMES`, Windows per-app graphics settings) | Vendor- and driver-specific, unverifiable inside the process, brittle across updates, and not a Seeky contract. They remain documented workarounds only. |
| Enumerate Vulkan from a second `ash`/`wgpu` stack in the engine | Duplicates the runtime's enumeration and can disagree with Dawn's backend/toggles; adds a second GPU stack and unsafe FFI. The runtime already has the exact list. |
| Persist `adapterIndex` and let the stock plugin select it | The index is process-context specific, can shift when adapters change, and is unsafe across restarts; it is only acceptable as an in-process resolution step, not a saved identity. |
| Bind an external Dawn instance/device | Adds a second runtime dependency, cross-DLL object matching and memory cost; violates the minimal-fork direction. |
| Isolate each adapter in a helper process | Conflicts with the no-sidecar architecture and adds process lifecycle and inference IPC. |
| Build a separate Linux runtime fork with a different patch stack | Doubles the maintenance and provenance surface; one pinned source with platform branches keeps the audit trail and the license/notices aligned. |

## Evidence

- [Dawn Vulkan request options](https://github.com/google/dawn/blob/v20261013.193955/include/dawn/native/VulkanBackend.h):
  `RequestAdapterOptionsVulkanUUIDs` and `AdapterPropertiesVulkanUUIDs`.
- [Dawn Vulkan filter](https://github.com/google/dawn/blob/v20261013.193955/src/dawn/native/vulkan/BackendVk.cpp):
  physical devices are filtered by `deviceUUID` and `driverUUID`.
- [Dawn D3D request option](https://github.com/google/dawn/blob/v20261013.193955/include/dawn/native/D3DBackend.h):
  `RequestAdapterOptionsLUID`.
- [ORT Linux device discovery](https://github.com/microsoft/onnxruntime/blob/2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff/onnxruntime/core/platform/linux/device_discovery.cc):
  `pci_bus_id` and `Discrete` metadata, no Dawn UUID.
- [ORT WebGPU plugin context](https://github.com/microsoft/onnxruntime/blob/2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff/onnxruntime/core/providers/webgpu/webgpu_context.cc):
  `adapterIndex` selection and adapter enumeration.
- The Windows qualification and dual-GPU evidence:
  [`2026-12-10-webgpu-adapter-identity/qualification.md`](../plans/2026-12-10-webgpu-adapter-identity/qualification.md).
- The Linux development validation is recorded with the new plan; the
  Intel + NVIDIA Linux host check is in
  [`maintainer-queue.md`](../plans/maintainer-queue.md).
