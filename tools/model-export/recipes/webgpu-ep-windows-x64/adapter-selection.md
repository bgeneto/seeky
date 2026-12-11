# Adapter-aware WebGPU development pack

The shipped 0.6.0 Windows wheel remains available for Automatic mode. The
development patch targets ONNX Runtime commit
`2b68ec0faadd6bdb0c8121f3bc16e4551e9975ff`. Use a clean source checkout and
build the patched plugin with Dawn's Windows D3D12 backend. Physical
selection is independent of accelerated weight loading.

From the Seeky checkout with the exact ORT source available:

```powershell
$env:SEEKY_ORT_WEBGPU_SOURCE = '<clean ORT checkout>'
python tools/model-export/tests/test_webgpu_adapter_patch.py
git -C $env:SEEKY_ORT_WEBGPU_SOURCE apply (Resolve-Path tools/model-export/recipes/webgpu-ep-windows-x64/select-physical-adapter.patch)
```

Use the pinned ORT Windows WebGPU build recipe with Visual Studio C++
and ATL, Dawn D3D12 support, and `--no_telemetry`. Stage the output plugin
with the DXC and Agility SDK files required by that build, the upstream
MIT license and third-party notices, and the Seeky notice.
`SEEKY_WEBGPU_LIB` points a development build at the staged DLL.

The maintainer validates both choices and the CPU-only and Automatic
paths on the same dual-GPU host before publishing a distinct asset and
signed manifest. The native plugin rejects a requested adapter if its
actual D3D12 LUID differs. Independently confirm which physical GPU runs
the benchmark using OS-level GPU activity.
