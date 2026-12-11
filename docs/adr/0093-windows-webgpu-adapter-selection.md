# ADR-0093 — Select the physical WebGPU adapter on Windows

- **Status:** Accepted (delegated: llm:gpt-6@revision-unavailable, 2026-12-10, ADR-0029)
- **Date:** 2026-12-10
- **Related:** ADR-0053, ADR-0057, ADR-0073, SPEC-0012 R43–R44 and R62–R64, SPEC-0014 R104, [adapter identity plan](../plans/2026-12-10-webgpu-adapter-identity/plan.md)

## Context

Seeky users with integrated and discrete graphics need to choose which
GPU runs the WebGPU models. The shipped 0.6.0 plugin accepts a Dawn
enumeration index and exposes no verified correspondence to the OS
inventory. The pinned Dawn D3D12 backend uses DXGI order but skips
adapters that fail its capability checks. Reusing an inventory ordinal
can consequently select a different GPU.

## Decision

- Add a Windows x64 capability to the existing optional ONNX Runtime
  WebGPU pack. Use the selected ORT hardware device's Windows LUID to
  constrain the D3D12 adapter request. Check the returned native
  D3D12 device LUID before publishing a session. The plugin advertises the
  capability in its ORT EP device metadata. The previous pack remains
  usable in Automatic mode.
- Offer **GPU device** beside the acceleration settings when at least
  two eligible named devices have persistent identities and the
  adapter-aware pack is installed. The first option is **Automatic**.
  A saved device preference can always be reset to Automatic even after
  a device disappears. CPU and WebGPU provider policies retain their
  own meaning. Saving an adapter alone does not turn on acceleration.
- Apply a change at the next process start. Present the saved choice,
  the current session choice, and a restart notice while they differ.
  Resolve the requested device before any WebGPU calibration or model
  session. A missing, ambiguous, unsupported or failed explicit
  selection reports a typed refusal and serves CPU. It does not silently
  use another physical GPU.
- Use a private hash of the Windows physical adapter key
  (`D3DKMT_PNP_KEY_HARDWARE`) to persist identity. Reject linked adapters
  and duplicate or unresolved key mappings. Resolve the choice against
  the current inventory to obtain the current LUID. Keep the LUID and
  raw PnP key out of settings and keep all three identity values out of
  diagnostics, copied logs and IPC. Translate a short-lived UI choice
  token to the private preference inside the engine. Report the
  confirmed device by name.
  Keep measurements and parity specific to the resolved physical adapter
  and driver. Keep settings without a choice compatible with Automatic.
- Pin the Windows development build to upstream ORT
  `2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff` and the patch in the pack
  recipe. A qualified pack uses a distinct asset identity and retains
  the source provenance, MIT license, and third-party notices. Preserve
  ORT 1.32 compatibility and keep the original Windows asset available
  for rollback with Automatic mode. Only the maintainer may authorize
  publication of the new pack and signed manifest.
- Retain CPU-first, local-only operation and the existing per-workload
  Auto, background acceleration and parity gates. Switches do not
  change the embedding space or trigger a rebuild.

## Alternatives considered

| Option | Disposition |
|---|---|
| Pass the Seeky inventory number as `adapterIndex` | Dawn can remove unsupported entries, changing the meaning of an ordinal. |
| Bind an external Dawn instance and device | Requires matching cross-DLL Dawn objects, adds another runtime dependency and increases memory and maintenance cost. |
| Isolate adapters in helper processes | Conflicts with Seeky's no-sidecar architecture and adds a process lifecycle and inference IPC. |

## Evidence

- [Pinned ORT WebGPU factory](https://github.com/microsoft/onnxruntime/blob/plugin-ep-webgpu/v0.6.0/onnxruntime/core/providers/webgpu/ep/factory.cc) exposes hardware device metadata and the single-device session factory.
- [Pinned Dawn D3D backend](https://github.com/google/dawn/blob/v20261013.193955/src/dawn/native/d3d/BackendD3D.cpp) supports a LUID-constrained request and skips some adapters during ordinal enumeration.
- [Windows physical adapter PnP key](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmthk/ns-d3dkmthk-_d3dkmt_query_physical_adapter_pnp_key) provides a device key from the live adapter handle.
- Before publishing the optional pack, verify binding, fallback, parity,
  throughput, query latency, memory and pack size on real hardware. A
  missing or unverified target remains on CPU.
