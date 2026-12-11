# Linux selector development qualification

This record covers the adapter-aware **Linux x64** pack and the runtime-owned
Vulkan selector. It is development evidence; the Intel + NVIDIA Linux host
check remains the qualification gate.

## Candidate and build

| Field | Value |
|---|---|
| Pack | `ep/webgpu/0.6.0-seeky.1-linux-x64` |
| Manifest | `stable-2026.12.11.1`, minimum app 0.7.5 |
| Plugin | `libonnxruntime_providers_webgpu.so`, 20,943,656 bytes, SHA-256 `b07f4f96d40c9810e6e07a2300e653e9f02e238bd908844bbc888946309bf06e` |
| Notice | `SEEKY-NOTICE.txt` copied from `ADAPTER-SELECTION-NOTICE.txt`, 1,176 bytes, SHA-256 `739a41aee07b0a1ceebc6c4055fff7468afc83ea87444f8abee15568fdd5a12d` |
| Pack payload | 21,280,700 bytes across four files |
| Source | ONNX Runtime `2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff` + [`select-vulkan-adapter.patch`](../../../tools/model-export/recipes/webgpu-ep-linux-x64/select-vulkan-adapter.patch) |
| Build | WSL2 Debian x86_64, GCC 14.2, CMake 3.31.6, Ninja 1.12, Dawn Vulkan, Release |
| Binary floor | at most `GLIBC_2.38` and `GLIBCXX_3.4.31`; compatible with Ubuntu 24.04 and current distributions |

The build command is in
[`adapter-selection.md`](../../../tools/model-export/recipes/webgpu-ep-linux-x64/adapter-selection.md).
The Linux version script exports `CreateEpFactories`, `ReleaseEpFactory` and
`SeekyWebGpuEnumerateAdaptersV1@@VERS_1.0.0`; `ldd` lists only
libstdc++/libm/libgcc/libc, so the plugin has no hard ORT or Vulkan
dependency (Dawn opens the system Vulkan loader at runtime).

The ABI is frozen at V1: the pack's `static_assert` and the engine's
compile-time assertions both pin the struct to 376 bytes with fixed offsets
(`luid` 16, `device_uuid` 24, `driver_uuid` 40, `name` 56,
`driver_version` 312). Any layout change needs a new
`SeekyWebGpuEnumerateAdaptersV2` symbol and ABI version.

## Export probe

A `ctypes` harness (`test_linux_adapter_export_returns_the_runtime_adapters`,
run with `SEEKY_WEBGPU_LIB` pointing at the staged `.so`) loaded the built
plugin and called `SeekyWebGpuEnumerateAdaptersV1` for the count and the
entries. With `SEEKY_ORT_WEBGPU_SOURCE` pointing at a clean checkout of the
re-imported pinned tree, all five Linux recipe tests pass, including
`git apply --check` and the export call. On the available WSL2 host it
returned one adapter:

```text
count 1
0 llvmpipe: Mesa 25.0.7-2+deb13u1 (LLVM 19.1.7) 0.0.1
  vendor 0x10005, device 0, discrete 0, software 1,
  identity_kind 2, device_uuid 6d657361…, driver_uuid 6c6c766d…,
  driver_version vulkan-1
```

The adapter has a nonzero UUID but is a software Vulkan device. The engine
intentionally filters software, zero-UUID, zero-driver-UUID and duplicate
entries, so the picker is absent on this host and Automatic keeps the stock
path. This is the expected WSL2 limitation; a physical Intel + NVIDIA Linux
host is queued for the selection correctness gate. No zero-UUID runtime
adapter was available, so that refusal row is unit-tested only.

## Engine and unit evidence

- Windows and Linux `cargo test -p seeky-infer --lib webgpu`: 30 Windows and
  35 Linux tests pass. The Linux additions cover runtime enumeration,
  device-only key derivation, driver-UUID-only calibration reset, zero
  device/driver UUID, duplicate device UUID, software filtering, and the
  platform binding options.
- The Windows full suite/clippy/deny log `phase2-final-win.log` ends
  `ALL GREEN`; the Linux full workspace suite and clippy log
  (`phase2-final-linux.log`) finished with exit 0 (143 test binaries, no
  failures). After the final serialization test was added, both trees were
  rerun: `phase2-final2-win.log` ends `ALL GREEN` and
  `phase2-final2-linux.log` has 143 test binaries and clippy exit 0.
- `cargo test -p seeky-provision` passes after the notice change
  (`webgpu_pack_notice_names_dawn_dxc`,
  `webgpu_pack_sizes_are_reported_per_platform`).
- The Phase 2 Windows hardware regression re-ran the full
  `cargo test -p seeky-infer --features hw-tests --test webgpu_hw` suite
  (6 passed) and `explicit_webgpu_adapter_runs_on_selected_gpu` with the
  corrected `0.6.0-seeky.2` pack after the `AdapterBinding` refactor:
  confirmed RTX 3090, speed test 3.25x weighted (embedder 3.78x,
  reranker 4.72x, OCR tie); the Intel selection also re-confirmed
  `Intel(R) Graphics` (CPU winner, as expected for the iGPU). The LUID path
  still works on both adapters.
- The Linux engine path was exercised end to end in WSL: `ModelRegistry::init`
  registered the staged Linux pack, `webgpu_adapter_choices()` loaded
  `SeekyWebGpuEnumerateAdaptersV1` through the ORT-registered library, and the
  lavapipe entry was filtered as `is_software=1`; the explicit-adapter
  hardware test then skipped cleanly with "no selectable WebGPU adapter".
- `cargo check -p seeky-infer -p seeky-engine` passes in both environments.
- The Windows `webgpu_hw` explicit test compiles on Linux; the WSL2 host has no
  selectable physical adapter, so the hardware selection run is the
  Intel + NVIDIA Linux host gate.
- `python -m unittest tools.model-export.tests.test_linux_adapter_patch`:
  identity, option names, Vulkan request/verification, ABI version, static
  layout assertions and the C/Rust field layout match.
- `python -m pytest tools/model-export/tests/test_stage_pack.py` (21 passed):
  the manifest IDs, the manual source-built allowlist, the distinct stock and
  adapter notices, and the pinned `.1` notice hash.
- The full model-export suite needs the pinned onnx/numpy environment and was
  not collected on this host; the two pack-related files above are the ones
  this plan changes.
- The committed Windows pack and its LUID path are unchanged.

## Desktop evidence

- `npm run test:unit`: 614 tests pass (613 before the new cross-source
  diagnostics test), including the Linux picker and the rule that an
  independent Linux inventory and Vulkan list are never matched by index
  alone.
- `npm run format:check`, `npm run theme:check`, `npm run i18n:check` and
  `npm run build` pass.

## Pack and provisioning

The manifest asset uses the four staged files and the pinned hashes above.
`webgpu_pack_surface` and `committed_manifest` are updated for the Linux
asset, the adapter notice, the content-addressed digest count and the sizes.
The pack is staged at its manifest path; the source-built asset is on the
narrow D-0156 manual-staging allowlist (the stock `pack.json` still stages
the upstream wheel). Uploading/publishing the draft and the public release
remain maintainer actions (AGENTS.md §4.5).

## Limitations

- No physical Linux GPU was available in this environment; lavapipe is a
  software adapter and is correctly not selectable.
- The Linux runtime list and the sysfs inventory are independent. The picker
  omits the Windows inventory index on Linux, and diagnostics do not mark a
  sysfs adapter unless name and index both agree.
- The pack verifies the created Dawn adapter against the saved Vulkan UUIDs.
  ORT's EP device is only the attach slot; its `pci_bus_id` metadata is not
  assumed to match the runtime list (Decision D4).
- No Linux performance or quality claim is made; the selector is the only
  Linux delta.
- The manifest points at the public asset release; `v0.7.5` and
  `assets-stable-2026.12.11.1` are published.
