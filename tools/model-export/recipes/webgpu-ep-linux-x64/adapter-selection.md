# Build the adapter-aware Linux WebGPU pack

The Linux pack targets ONNX Runtime commit
`2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff`. It is built from the same
pinned source and recipe rules as the Windows pack, with the
Linux-specific [`select-vulkan-adapter.patch`](select-vulkan-adapter.patch)
and without the Windows DXC/Agility patch.

## Patch contents

- `SeekyWebGpuEnumerateAdaptersV1`: a versioned C ABI export that
  enumerates the runtime's Dawn Vulkan adapters and returns the public
  fields plus the private device/driver UUIDs (see the fixed-size struct in
  the patch and the Rust mirror in
  `crates/seeky-infer/src/webgpu_adapter/linux_adapters.rs`).
- Provider options
  `ep.webgpuexecutionprovider.seekyAdapterUuid` and
  `ep.webgpuexecutionprovider.seekyAdapterDriverUuid`: a 32-character
  lowercase hex device/driver UUID pair. Both are required together.
- The Vulkan request chains `RequestAdapterOptionsVulkanUUIDs`; the
  created adapter is verified with `AdapterPropertiesVulkanUUIDs`. A
  mismatch or a missing symbol falls back to CPU; the stock pack keeps
  Automatic.

The Windows pack is not rebuilt by this recipe. Its LUID patch and
`0.6.0-seeky.2` artifact remain the Windows provenance.

## Build (WSL2 Debian x86_64)

```bash
# A clean checkout of the pinned ONNX Runtime source, with submodules and
# the Linux toolchain (gcc/g++, cmake, ninja, python3 with numpy/packaging).
git -C <ort-source> apply \
  tools/model-export/recipes/webgpu-ep-linux-x64/select-vulkan-adapter.patch
python3 <ort-source>/tools/ci_build/build.py \
  --build_dir ~/seeky-ort-build --config Release --update --build \
  --skip_submodule_sync --skip_tests --use_webgpu shared_lib \
  --no_telemetry --cmake_generator Ninja --parallel 8
cmake --build ~/seeky-ort-build/Release \
  --target onnxruntime_providers_webgpu --parallel 8
```

The resulting `libonnxruntime_providers_webgpu.so` is linked with the
Linux version script that exports `CreateEpFactories`, `ReleaseEpFactory`
and `SeekyWebGpuEnumerateAdaptersV1`. The stock Linux and macOS recipes and
their `SEEKY-NOTICE.txt` files are unchanged; the `0.6.0-seeky.1` asset
uses [`ADAPTER-SELECTION-NOTICE.txt`](ADAPTER-SELECTION-NOTICE.txt) as its
notice. The built plugin needs at most `GLIBC_2.38` and `GLIBCXX_3.4.31`
(Debian 13), compatible with Ubuntu 24.04 and current distributions.

Stage the `.so` at
`ep/webgpu/<version>/linux-x64/libonnxruntime_providers_webgpu.so` with the
ORT `LICENSE.txt`, `ThirdPartyNotices.txt` and this recipe's
`ADAPTER-SELECTION-NOTICE.txt` copied as `SEEKY-NOTICE.txt`. Compute the
SHA-256 of every file, update the Linux asset in
`crates/seeky-provision/manifests/stable.json` and publish the staged
directory from the maintainer machine (the D-0156 manual path for a
source-built pack; the stock `pack.json` recipe still stages the original
wheel). Publication is a maintainer action (ADR-0042 / AGENTS.md §4.5).

The C struct is frozen by `static_assert` (size 376, fixed offsets); the
Rust mirror has the same compile-time assertions. A future layout change
needs `SeekyWebGpuEnumerateAdaptersV2` and a new ABI version, so an older
engine's buffer can never be overrun.

## Development verification

- `SEEKY_WEBGPU_LIB` points at the staged `.so`.
- `SEEKY_TEST_WEBGPU_GPU_NAME` selects the adapter name for the
  `explicit_webgpu_adapter_runs_on_selected_gpu` hardware test.
- On a software Vulkan device (WSL2 lavapipe) the enumeration returns a
  nonzero UUID but `is_software=1`; a software adapter, a zero `deviceUUID`,
  a zero `driverUUID`, or a duplicate `deviceUUID` is intentionally not
  selectable. The Intel + NVIDIA Linux host check in the maintainer queue
  is the qualification gate.
