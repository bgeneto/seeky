# Development validation

Both selections passed with the installed ORT 1.32 runtime, the pinned
Bekko A8M graph and an adapter-aware Windows development pack. Each
test ran in a fresh process. The provider checked the native D3D12
device against the requested LUID before creating the session.
The test required a query embedding with WebGPU still active.

| Requested adapter | Native binding | Query embedding |
|---|---|---|
| NVIDIA GeForce RTX 3090 | Confirmed | Passed |
| Intel(R) Graphics | Confirmed | Passed |

Run `cargo test -p seeky-infer --features hw-tests --test webgpu_hw explicit_webgpu_adapter_runs_on_selected_gpu -- --exact --nocapture`
with `SEEKY_ORT_LIB`, `SEEKY_WEBGPU_LIB`, `SEEKY_MODEL_DIR`, and
`SEEKY_TEST_WEBGPU_GPU_NAME` set. Repeat with the other adapter name in
a new process.

The development build used the stock pack's pinned DXC DLL because the
workstation's Visual Studio installation lacks ATL for a source build of
DXC. Telemetry was disabled. A reproducible release pack, the full R46
budget and parity matrix, and the native Settings restart flow remain
S4.1. This check makes no relative speed or memory claim.
