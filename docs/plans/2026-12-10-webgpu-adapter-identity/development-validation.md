# Development validation

Release qualification for the 0.7.5 Windows pack and native restart flow
is recorded in [qualification.md](qualification.md).

Both selections returned an embedding with WebGPU active in separate
processes. The first development pack read the wrong session-option key,
so these runs did not verify that either session used the requested GPU.
The maintainer observed RTX 3090 activity with Intel selected in the
desktop speed test. The physical-device conclusions from these runs are
withdrawn.

| Requested adapter | Name reported by Seeky | Query embedding |
|---|---|---|
| NVIDIA GeForce RTX 3090 | NVIDIA GeForce RTX 3090 | Passed |
| Intel(R) Graphics | Intel(R) Graphics | Passed |

Run `cargo test -p seeky-infer --features hw-tests --test webgpu_hw explicit_webgpu_adapter_runs_on_selected_gpu -- --exact --nocapture`
with `SEEKY_ORT_LIB`, `SEEKY_WEBGPU_LIB`, `SEEKY_MODEL_DIR`, and
`SEEKY_TEST_WEBGPU_GPU_NAME` set. Repeat with the other adapter name in
a new process.

The development build used the stock pack's pinned DXC DLL because the
workstation's Visual Studio installation lacks ATL for a source build of
DXC. Telemetry was disabled. A reproducible release pack, the full R46
budget and parity matrix, and the native Settings restart flow remain
S4.1. This check makes no relative speed or memory claim.

## Corrected 0.7.5 candidate

The revised Windows pack reads the stored ORT option
`ep.webgpuexecutionprovider.seekyUseEpAdapter`. Its DLL SHA-256 is
`6d30790e646fd9e0e459d9d8c9b70def7531cb2d93d8c60f3d93fef1066a3a4a`.
Both devices passed query inference and the Settings speed-test workload
with the embedder, reranker, and OCR packs present. The test ran in a
separate process for each choice. Windows GPU Engine counters were
filtered to that process and mapped to DXGI adapter names. The compute or
3D activity was on the requested adapter in both runs. Raw LUIDs are not
included in this report.

| Requested adapter | GPU Engine activity for the test process | Result |
|---|---|---|
| Intel(R) Graphics | Intel(R) Graphics | Passed |
| NVIDIA GeForce RTX 3090 | NVIDIA GeForce RTX 3090 | Passed |

The candidate's optional Windows pack is 42,703,550 bytes downloaded and
installed. During an earlier test of the first candidate, one window took
5.05 s to show. Its app setup callback started after 3.16 s, compared with
0.34 s on a subsequent 2.19 s launch. The app builds the Tauri WebView
before that callback, and model activation runs after the window appears.
This comparison is a startup diagnosis on a live library and does not
substitute for the controlled R6 gate.
